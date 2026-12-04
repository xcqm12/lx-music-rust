#!/usr/bin/env python3
"""integrity-verify 服务端参考实现（ForceCommand 受限命令）。

协议（与应用端 src/utils/integrityCheck.ts、src/rust/src/integrity 对应）：
  会话 A：stdin = "CHALLENGE"
            → stdout = "NONCE <expiry>.<mac>"（无状态签名令牌，120s 内有效）
  会话 B：stdin = JSON（一行）
            {certSha256, version, [bundleSha256, soSha256, nonce, sig]}
            → "OK ..." / "DENY <被否认的证书指纹或哈希>" / "ERR <原因>"
  旧客户端不发 CHALLENGE，直接发不带 nonce/sig 的 JSON（历史协议）。

客户端的两次请求是两条独立的 SSH 连接（两个服务端进程），所以 nonce 不能存在
进程内存里，这里用 integrity_key 对过期时间做 HMAC 作为无状态令牌；客户端只是
原样回传，不依赖设备时钟（车机系统时间经常不准）。

签名（v2）：HMAC-SHA256(integrity_key, "lx-integrity-v2|" + certSha256(去冒号小写)
  + "|" + bundleSha256 + "|" + soSha256 + "|" + nonce) 的十六进制。

判定：
  带 sig 的载荷    签名或 nonce 无效 → DENY 其声称的证书（重打包客户端伪造不了官方签名）
                  签名有效         → 证书白名单 → 产物白名单 → OK
  不带 sig 的载荷  require_signature 存在 → DENY 其声称的证书
                  否则（历史客户端）只比对证书白名单

配置目录（默认 /etc/report-relay，环境变量 LX_INTEGRITY_CONFIG_DIR 可覆盖）：
  integrity_key      hex 64；缺失时带签名的载荷返回 ERR（fail-open）
  allow_certs        每行一个证书指纹，行内 # 之后为注释；缺失/为空 → ERR
  allow_artifacts    每行一个 bundle / .so 的 SHA-256，格式 "<sha256>  <注释>"；
                     缺失视为空表。只追加不删除：每个在用版本的条目都要保留
  enforce_artifacts  标记文件：存在时产物不在白名单才 DENY；
                     不存在时只比对不拒绝（影子模式，先上线观察再启用）
  require_signature  标记文件：存在时拒绝一切未签名的载荷。
                     会连带拒绝仍在线的旧版本，启用前请确认旧版本已基本升级

fail-open：配置缺失、输入异常一律 ERR；只有显式 DENY 会让客户端自毁。

部署（与 report-relay 同机）：
  authorized_keys 中该用途的公钥追加
    restrict,command="/usr/local/bin/integrity-verify-server.py" ssh-ed25519 AAAA...

注意：更换签名证书或发布新版本时，必须先把新指纹 / 产物哈希加入白名单再发版
（顺序颠倒会导致合法版本被 DENY 自毁）。
"""

import hashlib
import hmac
import json
import os
import re
import secrets
import sys
import time

CONFIG_DIR = os.environ.get('LX_INTEGRITY_CONFIG_DIR', '/etc/report-relay')
NONCE_TTL = 120  # 秒
NONCE_PREFIX = 'lx-integrity-nonce|'
SIGN_PREFIX = 'lx-integrity-v2|'
HEX = re.compile(r'[0-9a-f]+\Z')


def _load_text(name):
    path = os.path.join(CONFIG_DIR, name)
    try:
        with open(path, encoding='utf-8') as f:
            return f.read()
    except OSError:
        return None


def _load_lines(name):
    """读取白名单：每行第一个空白分隔字段为指纹/哈希，行内 # 之后视为注释"""
    text = _load_text(name)
    if text is None:
        return None
    entries = []
    for line in text.splitlines():
        line = line.split('#', 1)[0].strip()
        if line:
            entries.append(line.split()[0])
    return entries


def _flag(name):
    """标记文件：存在即可读即视为开启"""
    return _load_text(name) is not None


def _mac(key, message):
    return hmac.new(key, message.encode(), hashlib.sha256).hexdigest()


def _normalize(value):
    return str(value).replace(':', '').strip().lower()


def _emit(text):
    print(text)
    sys.stdout.flush()


def _read_line():
    """逐行读取 stdin：挑战与载荷分别来自不同连接，每次只处理一行"""
    line = sys.stdin.readline()
    return line.strip() if line else ''


def _issue_nonce(key):
    expiry = int(time.time()) + NONCE_TTL
    # 附带随机量，令同一秒签发的令牌也互不相同
    random = secrets.token_hex(8)
    return '{}.{}.{}'.format(expiry, random, _mac(key, NONCE_PREFIX + '{}|{}'.format(expiry, random)))


def _nonce_valid(key, nonce):
    try:
        expiry, random, mac = nonce.split('.')
        int(expiry)
    except (AttributeError, ValueError):
        return False
    # compare_digest 只接受 ASCII：非十六进制输入一律视为无效，不能抛异常
    if not HEX.match(mac):
        return False
    if not hmac.compare_digest(_mac(key, NONCE_PREFIX + '{}|{}'.format(expiry, random)), mac):
        return False
    return int(expiry) >= int(time.time())


def _verify_signature(key, payload):
    """返回 None 表示通过，否则返回失败原因"""
    nonce = payload.get('nonce', '')
    sig = payload.get('sig', '')
    if not isinstance(nonce, str) or not isinstance(sig, str) or not sig:
        return 'missing signature'
    message = SIGN_PREFIX + '|'.join((
        _normalize(payload.get('certSha256', '')),
        _normalize(payload.get('bundleSha256', '')),
        _normalize(payload.get('soSha256', '')),
        nonce,
    ))
    sig = sig.strip().lower()
    if not HEX.match(sig) or not hmac.compare_digest(_mac(key, message), sig):
        return 'bad signature'
    if not _nonce_valid(key, nonce):
        return 'bad or expired nonce'
    return None


def main():
    first = _read_line()
    if not first:
        _emit('ERR empty input')
        return

    # 挑战请求：签发一次性令牌后即结束会话
    if first == 'CHALLENGE':
        key_hex = (_load_text('integrity_key') or '').strip().lower()
        if not key_hex:
            _emit('ERR integrity key missing')  # 旧服务器语义：客户端回退历史协议
            return
        _emit('NONCE ' + _issue_nonce(bytes.fromhex(key_hex)))
        return

    try:
        payload = json.loads(first)
        if not isinstance(payload, dict):
            raise ValueError('payload is not an object')
    except ValueError as e:
        _emit('ERR bad json: {}'.format(e))
        return

    allow_certs = _load_lines('allow_certs')
    if not allow_certs:
        _emit('ERR cert allowlist missing')  # fail-open
        return
    cert = _normalize(payload.get('certSha256', '')) if isinstance(payload.get('certSha256'), str) else ''
    if not cert:
        _emit('ERR certSha256 missing')
        return

    signed = 'sig' in payload or 'nonce' in payload
    if signed:
        key_hex = (_load_text('integrity_key') or '').strip().lower()
        if not key_hex:
            _emit('ERR integrity key missing')  # fail-open
            return
        key = bytes.fromhex(key_hex)
        if _verify_signature(key, payload):
            # 伪造声明（签名不过）：否认其声称的指纹，客户端比对本地实测后自毁
            _emit('DENY {}'.format(cert))
            return
    elif _flag('require_signature'):
        # 未签名的载荷不可信（可随意谎报官方指纹）：按声称的指纹否认
        _emit('DENY {}'.format(cert))
        return

    if cert not in {_normalize(c) for c in allow_certs}:
        _emit('DENY {}'.format(cert))
        return

    # 产物白名单（bundle / .so）：新版载荷才带；影子模式下不拒绝
    enforce_artifacts = _flag('enforce_artifacts')
    allow_artifacts = _load_lines('allow_artifacts') or []
    unlisted = []
    for field in ('bundleSha256', 'soSha256'):
        value = payload.get(field, '')
        if not isinstance(value, str) or not value:
            continue
        if _normalize(value) not in {_normalize(a) for a in allow_artifacts}:
            unlisted.append(field)
    if unlisted:
        if enforce_artifacts:
            _emit('DENY {}'.format(_normalize(payload[unlisted[0]])))
            return
        _emit('OK integrity verified (unlisted: {})'.format(', '.join(unlisted)))
        return

    _emit('OK integrity verified')


if __name__ == '__main__':
    main()
