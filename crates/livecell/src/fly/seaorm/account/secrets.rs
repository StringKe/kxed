//! TOTP 密钥的落库加密接口。数据库泄露时 TOTP 密钥不随之泄露；实现把密文绑定到用户 id，密文被挪到另一个账户的行里解不开。

/// Fly 不依赖 `kxed-core`，加密由宿主接入：`kxed-plugins::livecell` 的 `TotpVault` 用应用主密钥 `Crypto` 实现它。
/// 所有进程必须用同一组密钥：一个进程写入的密文另一个进程要能解开。
pub trait TotpSealer: Send + Sync + 'static {
    /// 加密 `plaintext` 并绑定 `user`；取不到系统随机数时返回 `None`。
    fn seal(&self, user: i64, plaintext: &[u8]) -> Option<String>;

    /// 格式不对、没有一把密钥对得上或绑定的账户不符时返回 `None`。
    fn open(&self, user: i64, sealed: &str) -> Option<Vec<u8>>;

    /// 解得开、但不是当前密钥的当前格式时，返回按当前密钥重新加密的结果；已是当前密钥的当前格式或解不开时返回 `None`。
    fn reseal(&self, user: i64, sealed: &str) -> Option<String>;
}
