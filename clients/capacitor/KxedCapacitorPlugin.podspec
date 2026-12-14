Pod::Spec.new do |s|
  s.name = 'KxedCapacitorPlugin'
  s.version = '0.1.0'
  s.summary = 'CapacitorJS native iOS plugin for kxed RPC, Keychain auth isolation, A/B+CAS OTA updater, and isolated SubWebView'
  s.license = 'MIT'
  s.homepage = 'https://github.com/kxed/kxed'
  s.author = 'kxed'
  s.source = { :git => 'https://github.com/kxed/kxed.git', :tag => s.version.to_s }
  s.source_files = 'ios/Sources/KxedCapacitorPlugin/**/*.swift'
  s.ios.deployment_target = '15.0'
  s.dependency 'Capacitor'
  s.swift_version = '5.9'
  s.frameworks = 'Security', 'CryptoKit', 'WebKit', 'Network', 'Compression'
end
