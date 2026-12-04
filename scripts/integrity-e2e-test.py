#!/usr/bin/env python3
"""防重打包校验的端到端测试（本地与 GitHub Actions 共用）。

两种模式：

protocol（默认）—— 按应用的真实调用方式做协议联调。CHALLENGE 与签名载荷是两条
独立的 SSH 连接（两个服务端进程），这里如实模拟：
  1. 以测试用证书指纹 / 密钥构建离线校验器 src/rust/examples/verify_apk
  2. 会话 A 取 nonce → Rust 计算签名 → 会话 B 提交载荷
  3. 断言服务端判定：正常、伪造签名、伪造 / 过期 nonce、产物未登记（影子 / 强制）、
     重打包证书、未签名谎报官方指纹（require_signature 开 / 关）、历史协议、
     冒号格式指纹、白名单缺失、服务器缺密钥

--cross-check <apk 目录> —— 对 CI 构建出的每个 APK 做双重参照验证：
  ① 独立的 Python 参照实现直接解析 APK Signing Block，证书指纹必须与 Rust 一致；
  ② 若找得到 apksigner，其输出中的证书摘要也必须与 Rust 一致。
  另外 bundle 与 .so 哈希必须取得到。

两种模式开头都会自检 apksigner 输出解析（标签格式随 build-tools 版本而变）。

用法：
  python scripts/integrity-e2e-test.py [--repo <仓库根>]
  python scripts/integrity-e2e-test.py --cross-check <apk目录>

退出码：0 全部通过；1 存在失败；2 环境/用法错误。
"""

import argparse
import glob
import hashlib
import hmac
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time

TEST_CERT = 'ab' * 32
TEST_KEY = 'aa' * 32
TEST_BUNDLE = 'cd' * 32
TEST_SO = 'ef' * 32
OTHER_CERT = '11' * 32
OTHER_BUNDLE = '22' * 32
HEX64 = re.compile(r'[0-9a-f]{64}\Z')

failures = []


def check(name, got, expect):
    """expect 为 'OK' / 'ERR' 时按前缀匹配（后缀可变），否则要求完全相等"""
    ok = got.startswith(expect) if expect in ('OK', 'ERR') else got == expect
    print('[{}] {}: {}'.format('PASS' if ok else 'FAIL', name, got))
    if not ok:
        failures.append(name)
        print('       expected: {}'.format(expect))


def require(name, ok, detail=''):
    """布尔断言"""
    print('[{}] {}{}'.format('PASS' if ok else 'FAIL', name, ': {}'.format(detail) if detail else ''))
    if not ok:
        failures.append(name)


def run(cmd, env=None, cwd=None, check_rc=True):
    proc = subprocess.run(cmd, env=env, cwd=cwd, stdout=subprocess.PIPE,
                          stderr=subprocess.STDOUT, text=True)
    if check_rc and proc.returncode != 0:
        print(proc.stdout)
        raise SystemExit('command failed ({}): {}'.format(proc.returncode, ' '.join(cmd)))
    return proc.stdout


def build_verifier(repo, with_key):
    """构建 examples/verify_apk；with_key 为真时注入测试用证书指纹与 HMAC 密钥"""
    target_dir = os.path.join(repo, 'src', 'rust', 'target')
    env = dict(os.environ, CARGO_TARGET_DIR=target_dir)
    for var in ('LX_INTEGRITY_CERT_SHA256', 'LX_INTEGRITY_HMAC_KEY'):
        env.pop(var, None)
    if with_key:
        env['LX_INTEGRITY_CERT_SHA256'] = TEST_CERT
        env['LX_INTEGRITY_HMAC_KEY'] = TEST_KEY
    run(['cargo', 'build', '--example', 'verify_apk',
         '--manifest-path', os.path.join(repo, 'src', 'rust', 'Cargo.toml')], env=env)
    exe = os.path.join(target_dir, 'debug', 'examples', 'verify_apk.exe' if os.name == 'nt' else 'verify_apk')
    if not os.path.isfile(exe):
        raise SystemExit('verifier not built: {}'.format(exe))
    return exe


class Session:
    """一次 SSH 受限命令会话 = 一个服务端进程"""

    def __init__(self, server, cfg_dir):
        self.proc = subprocess.Popen(
            [sys.executable, server], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
            text=True, env=dict(os.environ, LX_INTEGRITY_CONFIG_DIR=cfg_dir))

    def ask(self, line):
        self.proc.stdin.write(line + '\n')
        self.proc.stdin.flush()
        out = self.proc.stdout.readline()
        self.close()
        return out.strip()

    def close(self):
        try:
            self.proc.stdin.close()
        except OSError:
            pass
        self.proc.wait(timeout=15)


def make_config(base, key=TEST_KEY, certs=(TEST_CERT,), artifacts=(TEST_BUNDLE, TEST_SO), flags=()):
    cfg = tempfile.mkdtemp(dir=base)

    def write(name, text):
        with open(os.path.join(cfg, name), 'w', encoding='utf-8', newline='\n') as handle:
            handle.write(text)

    if key:
        write('integrity_key', key + '\n')
    if certs is not None:
        write('allow_certs', '# 发布证书\n' + ''.join('{}  # release\n'.format(c) for c in certs))
    if artifacts is not None:
        write('allow_artifacts', ''.join('{}  v1  # entry\n'.format(a) for a in artifacts))
    for flag in flags:
        write(flag, '')
    return cfg


def protocol_tests(server, exe, base):
    def challenge(cfg):
        out = Session(server, cfg).ask('CHALLENGE')
        return out[6:].strip() if out.startswith('NONCE ') else None

    def submit(cfg, payload):
        return Session(server, cfg).ask(json.dumps(payload))

    def rust_sign(nonce, cert, bundle, so):
        out = run([exe, '--sign', nonce, cert, bundle, so]).strip()
        return out if HEX64.match(out) else None

    def signed_flow(cfg, cert=TEST_CERT, bundle=TEST_BUNDLE, so=TEST_SO, nonce=None, mutate=None):
        nonce = nonce or challenge(cfg)
        assert nonce, 'server did not issue a nonce'
        payload = {'certSha256': cert, 'bundleSha256': bundle, 'soSha256': so,
                   'version': 'e2e', 'nonce': nonce, 'sig': rust_sign(nonce, cert, bundle, so)}
        if mutate:
            mutate(payload)
        return submit(cfg, payload)

    cfg = make_config(base)
    parser_self_test()
    print('--- 签名有效 ---')
    check('正常流程（两条独立会话）', signed_flow(cfg), 'OK')
    shadow = signed_flow(cfg, bundle=OTHER_BUNDLE)
    check('产物未登记 · 影子模式（不拒绝）', shadow, 'OK')
    require('产物未登记 · 影子模式响应注明未登记项', 'unlisted: bundleSha256' in shadow)

    print('--- 签名 / nonce 伪造 ---')
    check('伪造签名', signed_flow(cfg, mutate=lambda p: p.update(sig=p['sig'][::-1])),
          'DENY ' + TEST_CERT)
    check('伪造 nonce（篡改令牌）',
          signed_flow(cfg, nonce='4102444800.deadbeef.' + '00' * 32), 'DENY ' + TEST_CERT)
    check('nonce 缺失', signed_flow(cfg, mutate=lambda p: p.pop('nonce')), 'DENY ' + TEST_CERT)

    # 过期令牌：按服务端算法自行签发一个过期时间在过去的令牌
    expired = int(time.time()) - 30
    mac = hmac.new(bytes.fromhex(TEST_KEY),
                   'lx-integrity-nonce|{}|deadbeefdeadbeefdeadbeef'.format(expired).encode(),
                   hashlib.sha256).hexdigest()
    check('过期 nonce', signed_flow(cfg, nonce='{}.deadbeefdeadbeefdeadbeef.{}'.format(expired, mac)),
          'DENY ' + TEST_CERT)

    print('--- 证书与产物白名单 ---')
    check('重打包证书（签名有效但不在白名单）', signed_flow(cfg, cert=OTHER_CERT), 'DENY ' + OTHER_CERT)
    strict = make_config(base, flags=('enforce_artifacts',))
    check('产物未登记 · 强制模式', signed_flow(strict, bundle=OTHER_BUNDLE), 'DENY ' + OTHER_BUNDLE)
    check('产物均已登记 · 强制模式', signed_flow(strict), 'OK')

    print('--- 未签名载荷 ---')
    unsigned = lambda cert: submit(cfg, {'certSha256': cert, 'version': 'e2e'})
    check('历史协议 · 官方证书（兼容旧版本）', unsigned(TEST_CERT), 'OK')
    check('历史协议 · 非白名单证书', unsigned(OTHER_CERT), 'DENY ' + OTHER_CERT)
    check('历史协议 · 冒号大写格式指纹（Kotlin 旧路径）',
          submit(cfg, {'certSha256': ':'.join(TEST_CERT[i:i + 2] for i in range(0, 64, 2)).upper()}),
          'OK')
    enforcing = make_config(base, flags=('require_signature',))
    check('未签名谎报官方指纹 · require_signature 开启',
          Session(server, enforcing).ask(json.dumps({'certSha256': TEST_CERT, 'version': 'e2e'})),
          'DENY ' + TEST_CERT)

    print('--- fail-open ---')
    check('证书白名单缺失', Session(server, make_config(base, certs=None)).ask(
        json.dumps({'certSha256': TEST_CERT})), 'ERR')
    nokey = make_config(base, key=None)
    check('服务器缺密钥 · 签名载荷', signed_flow(nokey, nonce=challenge(cfg)), 'ERR')
    check('服务器缺密钥 · CHALLENGE（客户端回退历史协议）', Session(server, nokey).ask('CHALLENGE'), 'ERR')
    check('非 JSON 输入', Session(server, cfg).ask('CHALLENGE-ish garbage'), 'ERR')


def find_apksigner():
    """定位 apksigner：优先环境变量 APKSIGNER，其次 ANDROID_HOME / ~/Android/Sdk 下版本最高的 build-tools"""
    explicit = os.environ.get('APKSIGNER')
    if explicit:
        return explicit
    android_home = os.environ.get('ANDROID_HOME') or os.environ.get('ANDROID_SDK_ROOT')
    candidates = []
    for root in (android_home, os.path.join(os.path.expanduser('~'), 'Android', 'Sdk')):
        if root and os.path.isdir(os.path.join(root, 'build-tools')):
            candidates += glob.glob(os.path.join(root, 'build-tools', '*', 'apksigner*'))
    candidates = [c for c in candidates if os.path.splitext(c)[1] in ('', '.bat', '.exe')]
    if not candidates:
        return None

    def version(path):
        folder = re.split(r'[\\/]', path)[-2]
        return [int(x) if x.isdigit() else 0 for x in folder.split('.')]

    return max(candidates, key=version)


def reference_cert_sha256(apk_path):
    """独立于 Rust 的参照实现：直接解析 APK Signing Block（v3 优先、其次 v2），
    取首个签名者首个证书 DER 的 SHA-256。与 Rust 侧互为印证，不依赖 apksigner。"""
    def u32(buf, offset):
        return int.from_bytes(buf[offset:offset + 4], 'little')

    with open(apk_path, 'rb') as handle:
        size = handle.seek(0, os.SEEK_END)
        tail_len = min(size, 22 + 65535)
        handle.seek(size - tail_len)
        tail = handle.read(tail_len)
        # 从尾部向前找 EOCD：注释长度必须恰好延伸到文件末尾
        eocd = tail_len - 22
        while eocd >= 0 and not (tail[eocd:eocd + 4] == b'PK\x05\x06'
                                 and int.from_bytes(tail[eocd + 20:eocd + 22], 'little') == tail_len - eocd - 22):
            eocd -= 1
        if eocd < 0:
            return None
        cd_offset = int.from_bytes(tail[eocd + 16:eocd + 20], 'little')
        if cd_offset < 32:
            return None
        handle.seek(cd_offset - 24)
        footer = handle.read(24)
        if footer[8:] != b'APK Sig Block 42':
            return None
        block_size = int.from_bytes(footer[:8], 'little')
        handle.seek(cd_offset - block_size - 8)  # 块首 u64
        if int.from_bytes(handle.read(8), 'little') != block_size:
            return None
        pairs = handle.read(block_size - 24)

    values = {}
    pos = 0
    while pos + 12 <= len(pairs):
        pair_size = int.from_bytes(pairs[pos:pos + 8], 'little')
        if pair_size < 4 or pos + 8 + pair_size > len(pairs):
            return None
        values[u32(pairs, pos + 8)] = pairs[pos + 12:pos + 8 + pair_size]
        pos += 8 + pair_size
    signers = values.get(0xf05368c0) or values.get(0x7109871a)  # v3 优先，其次 v2
    if not signers:
        return None
    signer = signers[8:8 + u32(signers, 4)]  # [总长][signer 长][signer …]
    signed = signer[4:4 + u32(signer, 0)]  # [长][signed_data][签名 …]
    certificates = signed[4 + u32(signed, 0) + 4:]  # 跳过 digests 与 certificates 的长度前缀
    return hashlib.sha256(certificates[4:4 + u32(certificates, 0)]).hexdigest()


def apksigner_cert_sha256_set(output):
    """从 `apksigner verify --print-certs` 的输出提取证书 SHA-256 集合。

    标签格式会随 apksigner 版本变化，已观察到两种：
    `Signer #1 certificate …`（build-tools 34～36）与 `V2 Signer: certificate …`
    （build-tools 37，仅 v2 签名的 APK），因此只按摘要字段匹配。
    SourceStamp 等附加签名不是 APK 本体的签名者，跳过。
    """
    digests = set()
    for line in output.splitlines():
        if 'Stamp' in line:
            continue
        match = re.search(r'certificate SHA-256 digest:\s*([0-9a-fA-F]{64})\b', line)
        if match:
            digests.add(match.group(1).lower())
    return digests


def parser_self_test():
    """apksigner 输出解析的自检：两种标签格式都要认，附加签名要排除"""
    print('--- apksigner 输出解析（自检）---')
    older = 'Signer #1 certificate DN: CN=X\nSigner #1 certificate SHA-256 digest: {}\n'.format('ab' * 32)
    newer = 'V2 Signer: certificate DN: CN=X\nV2 Signer: certificate SHA-256 digest: {}\n'.format('cd' * 32)
    stamped = newer + 'SourceStamp Signer: certificate SHA-256 digest: {}\n'.format('ef' * 32)
    require('旧版格式（Signer #1）', apksigner_cert_sha256_set(older) == {'ab' * 32})
    require('build-tools 37 格式（V2 Signer:）', apksigner_cert_sha256_set(newer) == {'cd' * 32})
    require('排除 SourceStamp 等附加签名', apksigner_cert_sha256_set(stamped) == {'cd' * 32})


def cross_check_apks(exe, apk_dir):
    parser_self_test()  # CI 只执行本模式，解析规则的自检不能只放在协议测试里
    apksigner = find_apksigner()
    if apksigner:
        print('apksigner: {} (version {})'.format(apksigner, run([apksigner, '--version']).strip()))
    else:
        print('apksigner: 未找到（可设置 APKSIGNER 或 ANDROID_HOME）—— 仅与独立 Python 参照实现比对')
    apks = sorted(glob.glob(os.path.join(apk_dir, '**', '*.apk'), recursive=True))
    if not apks:
        raise SystemExit('no .apk under {}'.format(apk_dir))
    for apk in apks:
        name = os.path.basename(apk)
        fields = dict(re.findall(r'^(certSha256|bundleSha256|soSha256)\s*=\s*(\S+)', run([exe, apk]), re.M))
        ours = fields.get('certSha256', '').replace(':', '').lower()
        check('{} · 证书指纹与独立 Python 参照实现一致'.format(name), ours, reference_cert_sha256(apk) or '')
        if apksigner:
            # apksigner 验证失败（非零退出）时不能让整个脚本中止：原样打印输出，该条判失败
            proc = subprocess.run([apksigner, 'verify', '--print-certs', apk], stdout=subprocess.PIPE,
                                  stderr=subprocess.STDOUT, text=True)
            digests = apksigner_cert_sha256_set(proc.stdout)
            if proc.returncode != 0 or not digests:
                print('--- apksigner verify --print-certs {}（退出码 {}，原始输出前 15 行）---'.format(name, proc.returncode))
                print('\n'.join(proc.stdout.splitlines()[:15]) or '<无输出>')
                print('---')
            # Rust 取首个签名者；apksigner 可能列出多个，只要求 Rust 的结果在其中
            require('{} · 证书指纹与 apksigner 一致'.format(name), ours in digests,
                    'apksigner 列出 {} 个签名者证书'.format(len(digests)))
        require('{} · bundle 哈希可取得'.format(name), HEX64.match(fields.get('bundleSha256', '')) is not None)
        require('{} · .so 哈希可取得'.format(name), HEX64.match(fields.get('soSha256', '')) is not None)


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--repo', default=os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
    parser.add_argument('--cross-check', metavar='DIR', help='对目录下的 APK 做 apksigner 交叉验证')
    args = parser.parse_args()

    repo = os.path.abspath(args.repo)
    server = os.path.join(repo, 'scripts', 'integrity-verify-server.py')
    base = tempfile.mkdtemp(prefix='lx-integrity-e2e-')
    try:
        if args.cross_check:
            cross_check_apks(build_verifier(repo, with_key=False), os.path.abspath(args.cross_check))
        else:
            protocol_tests(server, build_verifier(repo, with_key=True), base)
    finally:
        shutil.rmtree(base, ignore_errors=True)

    print()
    if failures:
        print('FAILED ({}): {}'.format(len(failures), ', '.join(failures)))
        sys.exit(1)
    print('ALL PASS')


if __name__ == '__main__':
    sys.exit(main())
