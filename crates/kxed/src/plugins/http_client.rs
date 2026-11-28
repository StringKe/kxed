pub use kxed_plugins::http_client::{
    AppCtxHttp, HttpClient, HttpClientCapability, HttpClientConfig, HttpClientError,
    HttpClientPlugin, HttpRequest, HttpResponse, Method, MAX_RESPONSE_BYTES,
};
#[cfg(feature = "testing")]
#[cfg_attr(docsrs, doc(cfg(feature = "testing")))]
pub use kxed_plugins::http_client::{FakeResponse, HttpFake, RecordedRequest};
