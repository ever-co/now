// SPDX-License-Identifier: Apache-2.0
//! Operator configuration, read from the environment at the composition root.
//!
//! Two rules, both inherited from the Stripe and Resend plugins' config:
//!
//! - **Configuration carries the NAME of the variable holding a secret, never the secret.** The
//!   access key and its secret are read once, at construction, through
//!   [`S3Config::access_key_id_env`] and [`S3Config::secret_access_key_env`]; neither value is
//!   ever logged, ever in an error, or ever in a `Debug` impl. What this struct holds — and what
//!   the boot log may therefore print in full — is an endpoint, a bucket, a region and two
//!   variable names.
//! - **A provider that is configured but cannot be built refuses to boot.** A deployment that set
//!   a bucket and forgot the credentials must not fall back to "accept uploads and drop them";
//!   that is a deployment which believes it is storing pictures and is not, and the only person
//!   who would find out is a seller looking at a broken image.
//!
//! # Why the bucket is the selector
//!
//! `EVER_NOW_STORAGE_S3_BUCKET` is what makes this provider live, rather than a
//! `EVER_NOW_STORAGE_PROVIDER=s3` switch. There is exactly one setting that cannot be defaulted and
//! cannot be guessed, and naming it directly means an operator cannot set the switch, forget the
//! bucket, and get a boot failure whose message is about the switch.

use ever_now_storage_api::StoreError;

/// The endpoint the S3 API is spoken to, e.g. `http://minio.example.svc:9000`.
pub const ENDPOINT_ENV: &str = "EVER_NOW_STORAGE_S3_ENDPOINT";
/// The bucket. Setting this is what selects the S3 provider.
pub const BUCKET_ENV: &str = "EVER_NOW_STORAGE_S3_BUCKET";
/// The region. Optional; [`DEFAULT_REGION`] when unset.
pub const REGION_ENV: &str = "EVER_NOW_STORAGE_S3_REGION";
/// The NAME of the variable holding the access key id. The name is configuration; the value is not.
pub const ACCESS_KEY_ID_ENV: &str = "EVER_NOW_STORAGE_S3_ACCESS_KEY_ID";
/// The NAME of the variable holding the secret access key. Likewise.
pub const SECRET_ACCESS_KEY_ENV: &str = "EVER_NOW_STORAGE_S3_SECRET_ACCESS_KEY";
/// Whether the bucket is addressed in the path (`/bucket/key`) rather than in the host. Default
/// **true**, because the usual target is `MinIO` — see [`S3Config::path_style`].
pub const PATH_STYLE_ENV: &str = "EVER_NOW_STORAGE_S3_PATH_STYLE";

/// The region assumed when none is configured.
///
/// `SigV4` requires a region in the credential scope whether or not the server has any concept of
/// one, and `MinIO`'s default is `us-east-1`. A signer with no default would make every self-host
/// deployment set a variable whose value it cannot meaningfully choose.
pub const DEFAULT_REGION: &str = "us-east-1";

/// The S3 provider's settings. Everything here is safe to print.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct S3Config {
    /// Scheme, host and port. No trailing slash, no path.
    pub endpoint: String,
    /// The bucket objects live in.
    pub bucket: String,
    /// The region named in the credential scope.
    pub region: String,
    /// The NAME of the variable holding the access key id.
    pub access_key_id_env: String,
    /// The NAME of the variable holding the secret access key.
    pub secret_access_key_env: String,
    /// `true` addresses the bucket as `<endpoint>/<bucket>/<key>`; `false` as
    /// `<bucket>.<host>/<key>`.
    ///
    /// **Default `true`.** The usual target is `MinIO` at a name like `minio.example.svc:9000`, an
    /// in-cluster service name with no wildcard DNS beneath it: virtual-hosted addressing there
    /// resolves `<bucket>.minio.example.svc`, which does not exist. AWS itself accepts both,
    /// so the default that works everywhere this actually runs is the one that is on.
    pub path_style: bool,
}

impl S3Config {
    /// Builds the configuration from raw values, without touching process-global state.
    ///
    /// Kept pure so the refusals below have executable coverage and so tests do not race each
    /// other on the environment — mutating it is `unsafe` in edition 2024, and this workspace
    /// forbids unsafe code. [`S3Config::from_env`] is the only caller that reads variables.
    ///
    /// Returns `Ok(None)` when no bucket is set: that is not a misconfiguration, it is a
    /// deployment that has not chosen this provider.
    ///
    /// # Errors
    /// [`StoreError::Rejected`] naming the variable that is wrong — a bucket with no endpoint, a
    /// malformed endpoint, or an unreadable `EVER_NOW_STORAGE_S3_PATH_STYLE`.
    pub fn from_parts(
        endpoint: Option<&str>,
        bucket: Option<&str>,
        region: Option<&str>,
        path_style: Option<&str>,
    ) -> Result<Option<Self>, StoreError> {
        let bucket = bucket.map(str::trim).unwrap_or_default();
        if bucket.is_empty() {
            return Ok(None);
        }
        let endpoint = endpoint.map(str::trim).unwrap_or_default();
        if endpoint.is_empty() {
            return Err(rejected(format!(
                "{BUCKET_ENV} is set but {ENDPOINT_ENV} is not; a bucket with no endpoint names \
                 nowhere to put an object"
            )));
        }
        if !endpoint.starts_with("http://") && !endpoint.starts_with("https://") {
            return Err(rejected(format!(
                "{ENDPOINT_ENV} must start with `http://` or `https://` — `{endpoint}` names no \
                 scheme, and guessing one is how a deployment ends up sending its credentials in \
                 clear text"
            )));
        }
        let endpoint = endpoint.trim_end_matches('/');
        if endpoint
            .split_once("://")
            .is_none_or(|(_, host)| host.is_empty() || host.contains('/') || host.contains('@'))
        {
            return Err(rejected(format!(
                "{ENDPOINT_ENV} is a scheme, host and optional port — nothing else. `{endpoint}` \
                 carries a path or a userinfo section, and neither has a meaning here"
            )));
        }
        // A bucket name reaches a URL and, in path-style, the string that gets SIGNED. Anything
        // outside S3's own naming rules is either a request the server will refuse or — worse — a
        // path segment somebody chose. Refused at construction, where the operator is looking.
        let bucket_ok = (3..=63).contains(&bucket.len())
            && bucket
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '.'))
            && bucket.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
            && bucket.ends_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit());
        if !bucket_ok {
            return Err(rejected(format!(
                "{BUCKET_ENV} is 3 to 63 characters of lowercase letters, digits, `-` and `.`, \
                 starting and ending with a letter or a digit — `{bucket}` is not a bucket name S3 \
                 accepts"
            )));
        }
        let region = region.map(str::trim).filter(|value| !value.is_empty());
        let path_style = match path_style.map(str::trim) {
            // Unset and every spelling of "yes" mean the same thing — path-style is the default.
            None | Some("" | "1" | "true" | "yes" | "on") => true,
            Some("0" | "false" | "no" | "off") => false,
            Some(other) => {
                return Err(rejected(format!(
                    "{PATH_STYLE_ENV} is `{other}`, which is neither true nor false. Leave it \
                     unset for path-style addressing, which is what MinIO needs."
                )));
            }
        };
        Ok(Some(Self {
            endpoint: endpoint.to_owned(),
            bucket: bucket.to_owned(),
            region: region.unwrap_or(DEFAULT_REGION).to_owned(),
            access_key_id_env: ACCESS_KEY_ID_ENV.to_owned(),
            secret_access_key_env: SECRET_ACCESS_KEY_ENV.to_owned(),
            path_style,
        }))
    }

    /// Builds the configuration from the process environment — the production path.
    ///
    /// # Errors
    /// As [`S3Config::from_parts`].
    pub fn from_env() -> Result<Option<Self>, StoreError> {
        let read = |name: &str| std::env::var(name).ok();
        Self::from_parts(
            read(ENDPOINT_ENV).as_deref(),
            read(BUCKET_ENV).as_deref(),
            read(REGION_ENV).as_deref(),
            read(PATH_STYLE_ENV).as_deref(),
        )
    }

    /// The host header this endpoint and bucket imply.
    ///
    /// Signed, so it must be exactly what the request line carries: `SigV4` covers `host`, and a
    /// signature over `minio:9000` presented to `bucket.minio:9000` is a `SignatureDoesNotMatch`
    /// with nothing in it to say which of the two halves was wrong.
    #[must_use]
    pub fn host(&self) -> String {
        let raw = self
            .endpoint
            .split_once("://")
            .map_or(self.endpoint.as_str(), |(_, host)| host);
        if self.path_style {
            raw.to_owned()
        } else {
            format!("{}.{raw}", self.bucket)
        }
    }

    /// The absolute-path part of a request URI for `key`, bucket included where path-style puts it.
    #[must_use]
    pub fn request_path(&self, key: &str) -> String {
        if self.path_style {
            format!("/{}/{key}", self.bucket)
        } else {
            format!("/{key}")
        }
    }

    /// The full URL a request is sent to.
    #[must_use]
    pub fn url(&self, key: &str) -> String {
        let scheme = if self.endpoint.starts_with("https://") {
            "https"
        } else {
            "http"
        };
        format!("{scheme}://{}{}", self.host(), self.request_path(key))
    }
}

fn rejected(why: String) -> StoreError {
    StoreError::Rejected(why)
}

#[cfg(test)]
mod tests {
    use super::{DEFAULT_REGION, S3Config};

    fn config(bucket: Option<&str>, path_style: Option<&str>) -> Option<S3Config> {
        S3Config::from_parts(Some("http://minio:9000"), bucket, None, path_style)
            .expect("a well-formed configuration")
    }

    /// No bucket is not an error — it is a deployment that chose the other provider.
    ///
    /// # The control
    ///
    /// The same call WITH a bucket yields a configuration, so "returned None" is about the
    /// absent bucket and not about the constructor refusing everything.
    #[test]
    fn no_bucket_is_an_absence_and_not_a_refusal() {
        assert!(config(None, None).is_none());
        assert!(config(Some("   "), None).is_none());
        // The control.
        assert_eq!(
            config(Some("avatars"), None)
                .expect("a bucket selects the provider")
                .bucket,
            "avatars"
        );
    }

    /// A bucket with no endpoint is a refusal that names the variable to set.
    #[test]
    fn a_bucket_without_an_endpoint_refuses_and_says_which_variable() {
        let error = S3Config::from_parts(None, Some("avatars"), None, None)
            .expect_err("a bucket with nowhere to put it")
            .to_string();
        assert!(error.contains("EVER_NOW_STORAGE_S3_ENDPOINT"), "{error}");
    }

    /// An endpoint with no scheme is refused rather than guessed at.
    #[test]
    fn an_endpoint_without_a_scheme_is_refused() {
        for bad in ["minio:9000", "ftp://minio:9000", "http://minio:9000/bucket"] {
            assert!(
                S3Config::from_parts(Some(bad), Some("avatars"), None, None).is_err(),
                "`{bad}` must not be an endpoint"
            );
        }
        // The control: both schemes are accepted, so the refusals are about the shapes.
        for good in ["http://minio:9000", "https://s3.example.com"] {
            assert!(S3Config::from_parts(Some(good), Some("avatars"), None, None).is_ok());
        }
    }

    /// The region defaults rather than being demanded.
    #[test]
    fn the_region_defaults_to_us_east_1() {
        let default = config(Some("avatars"), None).expect("a configuration");
        assert_eq!(default.region, DEFAULT_REGION);
        let named = S3Config::from_parts(
            Some("http://minio:9000"),
            Some("avatars"),
            Some("eu-west-1"),
            None,
        )
        .expect("a configuration")
        .expect("a bucket");
        assert_eq!(named.region, "eu-west-1");
    }

    /// Path-style is the default, and the two addressing modes build different hosts and paths.
    #[test]
    fn path_style_is_the_default_and_decides_host_and_path() {
        let path = config(Some("avatars"), None).expect("a configuration");
        assert!(path.path_style, "the MinIO-shaped default");
        assert_eq!(path.host(), "minio:9000");
        assert_eq!(path.request_path("avatars/maya"), "/avatars/avatars/maya");
        assert_eq!(path.url("k"), "http://minio:9000/avatars/k");

        let virtual_hosted = config(Some("avatars"), Some("false")).expect("a configuration");
        assert!(!virtual_hosted.path_style);
        assert_eq!(virtual_hosted.host(), "avatars.minio:9000");
        assert_eq!(virtual_hosted.request_path("k"), "/k");

        // An unreadable value is refused rather than silently treated as false — the failure that
        // would cause (virtual-hosted addressing against a service name) is a DNS error whose
        // message says nothing about this variable.
        assert!(
            S3Config::from_parts(
                Some("http://minio:9000"),
                Some("avatars"),
                None,
                Some("maybe")
            )
            .is_err()
        );
    }

    /// A bucket name that is not one S3 accepts is refused where the operator can see it.
    ///
    /// The name reaches a URL and, path-style, the string that gets SIGNED — so `avatars/x`
    /// would be a caller choosing a path segment, not a bucket.
    #[test]
    fn a_malformed_bucket_name_is_refused() {
        for bad in [
            "ab",
            "Avatars",
            "avatars/x",
            "-avatars",
            "avatars-",
            "av atars",
        ] {
            assert!(
                S3Config::from_parts(Some("http://minio:9000"), Some(bad), None, None).is_err(),
                "`{bad}` must not be a bucket name"
            );
        }
        // The control: an ordinary name passes the same rule, so the refusals above are about the
        // shapes and not about the constructor refusing every bucket.
        assert!(config(Some("ever-now-avatars.dev"), None).is_some());
    }
}
