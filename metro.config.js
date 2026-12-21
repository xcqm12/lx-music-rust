const { getDefaultConfig, mergeConfig } = require('@react-native/metro-config')

/**
 * Metro configuration
 * https://facebook.github.io/metro/docs/configuration
 *
 * @type {import('metro-config').MetroConfig}
 */

// Rust / Gradle 构建目录里有上万个持续增删的临时文件（cargo 的 rmetaWyzfJ6 之类），
// 监视器扫到并在文件消失后 stat 会直接让 dev server 退出，所以要挡在依赖图之外
const blockList = [
  /[/\\]rust-core[/\\]target[/\\]/,
  /[/\\]src[/\\]rust[/\\]target[/\\]/,
  /[/\\]android[/\\]\.gradle[/\\]/,
  /[/\\]android[/\\]app[/\\]build[/\\]/,
  /[/\\]android[/\\]app[/\\]src[/\\]main[/\\]jniLibs[/\\]/,
]

const config = {
  resolver: {
    blockList,
    extraNodeModules: {
      // crypto: require.resolve('react-native-quick-crypto'),
      // stream: require.resolve('stream-browserify'),
      buffer: require.resolve('@craftzdog/react-native-buffer'),
    },
  },
}

module.exports = mergeConfig(getDefaultConfig(__dirname), config)
