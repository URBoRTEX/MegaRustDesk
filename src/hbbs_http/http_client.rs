use hbb_common::config::Config;
use hbb_common::log::info;
use hbb_common::proxy::{Proxy, ProxyScheme};
use reqwest::blocking::Client as SyncClient;
use reqwest::Client as AsyncClient;

macro_rules! configure_http_client {
    ($builder:expr, $Client: ty) => {
        configure_http_client!($builder, $Client, <$Client>::new())
    };
    ($builder:expr, $Client: ty, $fallback:expr) => {{
        // https://github.com/rustdesk/rustdesk/issues/11569
        // https://docs.rs/reqwest/latest/reqwest/struct.ClientBuilder.html#method.no_proxy
        let mut builder = $builder.no_proxy();
        let client = if let Some(conf) = Config::get_socks() {
            let proxy_result = Proxy::from_conf(&conf, None);

            match proxy_result {
                Ok(proxy) => {
                    let proxy_setup = match &proxy.intercept {
                        ProxyScheme::Http { host, .. } =>{ reqwest::Proxy::all(format!("http://{}", host))},
                        ProxyScheme::Https { host, .. } => {reqwest::Proxy::all(format!("https://{}", host))},
                        ProxyScheme::Socks5 { addr, .. } => { reqwest::Proxy::all(&format!("socks5://{}", addr)) }
                    };

                    match proxy_setup {
                        Ok(p) => {
                            // Scope authentication to the proxy transport. A default
                            // request header would also reach the destination API.
                            let p = if proxy.intercept.maybe_auth().is_some() {
                                p.basic_auth(&conf.username, &conf.password)
                            } else {
                                p
                            };
                            builder = builder.proxy(p);
                            match builder.build() {
                                Ok(client) => client,
                                Err(e) => {
                                    info!("Failed to create a proxied client: {}", e);
                                    $fallback
                                }
                            }
                        }
                        Err(e) => {
                            info!("Failed to set up proxy: {}", e);
                            $fallback
                        }
                    }
                }
                Err(e) => {
                    info!("Failed to configure proxy: {}", e);
                    $fallback
                }
            }
        } else {
            match builder.build() {
                Ok(client) => client,
                Err(e) => {
                    info!("Failed to create a client: {}", e);
                    $fallback
                }
            }
        };

        client
    }};
}

#[cfg(feature = "agent")]
pub(crate) fn account_client() -> Option<SyncClient> {
    // A redirect must not forward a private login body or address book.
    let builder = SyncClient::builder().redirect(reqwest::redirect::Policy::none());
    Some(configure_http_client!(builder, SyncClient, return None))
}

pub fn create_http_client() -> SyncClient {
    let builder = SyncClient::builder();
    configure_http_client!(builder, SyncClient)
}

pub fn create_http_client_async() -> AsyncClient {
    let builder = AsyncClient::builder();
    configure_http_client!(builder, AsyncClient)
}
