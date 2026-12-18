//! Static HTTP GET is sufficient for readers. PUT is an optional adapter, with
//! immutable objects and conditional catalog replacement. No credentials, proxy,
//! redirect, repository hostname or discovery endpoint is implicit.
use super::*;
use std::{io::Read, time::Duration};
use ureq::{http::HeaderValue, Agent};
use url::{Host, Url};

pub struct Http {
    base: Url,
    agent: Agent,
    authorization: Option<HeaderValue>,
}
impl Http {
    pub fn new(base: &str, token: Option<&str>) -> LangResult<Self> {
        if base.len() > 4096
            || base
                .chars()
                .any(|c| c.is_control() || c.is_whitespace() || c == '\\')
        {
            return Err("invalid registry URL".into());
        }
        let mut url = Url::parse(base).map_err(|_| "invalid registry URL")?;
        if !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
            || url.host().is_none()
        {
            return Err("registry URL cannot contain credentials, query or fragment".into());
        }
        let loopback = match url.host() {
            Some(Host::Ipv4(ip)) => ip.is_loopback(),
            Some(Host::Ipv6(ip)) => ip.is_loopback(),
            _ => false,
        };
        if !(url.scheme() == "https" || url.scheme() == "http" && loopback && token.is_none()) {
            return Err("use HTTPS or anonymous HTTP on a numeric loopback address".into());
        }
        if !url.path().ends_with('/') {
            url.path_segments_mut()
                .map_err(|_| "invalid registry base URL")?
                .push("");
        }
        let authorization = token
            .map(|token| -> LangResult<_> {
                if token.is_empty()
                    || token.len() > 4096
                    || !token.bytes().all(|b| b.is_ascii_graphic())
                {
                    return Err("invalid bearer token".into());
                }
                let mut value = HeaderValue::from_str(&format!("Bearer {token}"))
                    .map_err(|_| "invalid bearer token")?;
                value.set_sensitive(true);
                Ok(value)
            })
            .transpose()?;
        let agent = Agent::config_builder()
            .proxy(None)
            .max_redirects(0)
            .http_status_as_error(false)
            .max_response_header_size(32768)
            .timeout_global(Some(Duration::from_secs(30)))
            .timeout_connect(Some(Duration::from_secs(8)))
            .timeout_resolve(Some(Duration::from_secs(8)))
            .https_only(url.scheme() == "https")
            .build()
            .new_agent();
        Ok(Self {
            base: url,
            agent,
            authorization,
        })
    }
    fn url(&self, path: &str) -> LangResult<String> {
        // Only constant names and checked lower-case hex digests reach join().
        self.base
            .join(path)
            .map(String::from)
            .map_err(|_| "invalid registry path".into())
    }
    fn get(&self, path: &str, limit: usize) -> LangResult<Option<(Vec<u8>, Option<String>)>> {
        let mut request = self
            .agent
            .get(self.url(path)?)
            .header("Accept-Encoding", "identity");
        if let Some(token) = &self.authorization {
            request = request.header("Authorization", token.clone());
        }
        let mut response = request
            .call()
            .map_err(|_| "registry GET transport failure")?;
        match response.status().as_u16() {
            404 => return Ok(None),
            200 => {}
            status => return Err(format!("registry GET returned HTTP {status}")),
        }
        let h = response.headers();
        if h.contains_key("Content-Range")
            || h.get("Content-Encoding").is_some_and(|v| v != "identity")
        {
            return Err("expected a complete, unencoded registry object".into());
        }
        let etag = h
            .get("ETag")
            .and_then(|v| v.to_str().ok())
            .filter(|v| {
                v.starts_with('"')
                    && v.ends_with('"')
                    && v.len() >= 2
                    && v.len() <= 256
                    && v[1..v.len() - 1]
                        .bytes()
                        .all(|b| b.is_ascii_graphic() && b != b'"')
            })
            .map(str::to_owned);
        let expected = h
            .get("Content-Length")
            .map(|v| {
                v.to_str()
                    .ok()
                    .and_then(|s| s.parse::<usize>().ok())
                    .ok_or("invalid registry content length")
            })
            .transpose()?;
        if expected.is_some_and(|n| n > limit) {
            return Err("registry response exceeds byte limit".into());
        }
        let mut bytes = Vec::new();
        response
            .body_mut()
            .as_reader()
            .take(limit as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| "registry body read failed")?;
        if bytes.len() > limit || expected.is_some_and(|n| n != bytes.len()) {
            return Err("short or oversized registry response".into());
        }
        Ok(Some((bytes, etag)))
    }
    fn put(&self, path: &str, bytes: &[u8], etag: Option<&str>, mime: &str) -> LangResult<u16> {
        let mut request = self.agent.put(self.url(path)?).header("Content-Type", mime);
        if let Some(token) = &self.authorization {
            request = request.header("Authorization", token.clone());
        }
        request = if let Some(tag) = etag {
            request.header("If-Match", tag)
        } else {
            request.header("If-None-Match", "*")
        };
        let response = request
            .send(bytes)
            .map_err(|_| "registry PUT transport failure")?;
        Ok(response.status().as_u16())
    }
}
impl Source for Http {
    fn catalog(&self) -> LangResult<Option<Vec<u8>>> {
        Ok(self.get("catalog.json", MAX_CATALOG)?.map(|x| x.0))
    }
    fn archive(&self, sha256: &str, limit: usize) -> LangResult<Option<Vec<u8>>> {
        parse_hex::<32>(sha256)?;
        Ok(self
            .get(&format!("objects/{sha256}.inkpkg"), limit.min(MAX_ARCHIVE))?
            .map(|x| x.0))
    }
}
impl Target for Http {
    fn put_archive(&self, sha256: &str, bytes: &[u8]) -> LangResult<()> {
        if bytes.is_empty() || bytes.len() > MAX_ARCHIVE || fingerprint(bytes) != sha256 {
            return Err("invalid immutable object".into());
        }
        match self.put(
            &format!("objects/{sha256}.inkpkg"),
            bytes,
            None,
            "application/octet-stream",
        )? {
            200 | 201 | 204 => Ok(()),
            412 if self.archive(sha256, bytes.len())?.as_deref() == Some(bytes) => Ok(()),
            status => Err(format!("immutable upload returned HTTP {status}")),
        }
    }
    fn put_catalog(&self, previous: Option<&[u8]>, bytes: &[u8]) -> LangResult<()> {
        if bytes.is_empty() || bytes.len() > MAX_CATALOG {
            return Err("invalid catalog size".into());
        }
        let etag = if let Some(expected) = previous {
            let (actual, tag) = self
                .get("catalog.json", MAX_CATALOG)?
                .ok_or("catalog disappeared during publication")?;
            if actual != expected {
                return Err("catalog changed during upload".into());
            }
            Some(tag.ok_or("updating this HTTP catalog requires a strong ETag")?)
        } else {
            None
        };
        match self.put("catalog.json", bytes, etag.as_deref(), "application/json")? {
            200 | 201 | 204 => Ok(()),
            412 => Err("catalog changed during upload".into()),
            status => Err(format!("catalog upload returned HTTP {status}")),
        }
    }
}
