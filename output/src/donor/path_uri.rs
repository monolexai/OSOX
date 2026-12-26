use url::Url;

#[derive(Clone, Debug)]
pub struct PathUri(Url);

impl PathUri {
    pub fn parse(uri: &str) -> Result<Self, url::ParseError> {
        let parsed = Url::parse(uri)?;
        if parsed.scheme() != "file" {
            return Err(url::ParseError::RelativeUrlWithoutBase);
        }
        Ok(Self(parsed))
    }

    pub fn inferred_native_path_string(&self) -> String {
        let decoded = urlencoding::decode(self.0.path())
            .unwrap_or_else(|_| self.0.path().into())
            .into_owned();
        if let Some(host) = self.0.host_str().filter(|host| !host.is_empty()) {
            return format!("//{host}{}", decoded.replace('\\', "/"));
        }
        let drive_path = decoded.strip_prefix('/').filter(
            |path| matches!(path.as_bytes(), [drive, b':', ..] if drive.is_ascii_alphabetic()),
        );
        drive_path.unwrap_or(&decoded).replace('\\', "/")
    }
}
