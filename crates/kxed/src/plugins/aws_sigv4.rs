#[cfg(feature = "aws-sigv4a")]
pub use kxed_plugins::aws_sigv4::AwsSigV4aSigner;
pub use kxed_plugins::aws_sigv4::{
    sign, AwsCredentials, AwsSigV4Body, AwsSigV4Error, AwsSigV4Headers, AwsSigV4Options,
    AwsSigV4Request, AwsSigV4Scope, AwsSigner,
};
