//! Files kept on Google Drive (Python: `ultron/workings/core/drive.py`).
//!
//! The same promises as the Python module:
//! * every read (GET) is tried again by itself: three tries, waiting 10 then 30 seconds, on a 5xx, a 429, Drive's
//!   `rateLimitExceeded` 403, a timeout or a dropped connection;
//! * a write is tried again only where sending it twice is provably harmless: [`DriveFile::upload`] checks the
//!   file's MD5 before every try (its own content there means a failed-looking try saved it; anyone else's change
//!   means stop, never overwrite); [`DriveFolder::put`] looks for the file before a second create, so a try that
//!   failed but made the file never leaves two.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Result, anyhow, bail};
use md5::{Digest, Md5};
use reqwest::blocking::{Client, RequestBuilder, Response};
use serde_json::{Value, json};

use crate::gauth::TokenSource;
use crate::retry::{Policy, retry};

pub const API: &str = "https://www.googleapis.com/drive/v3/files";
pub const UPLOAD: &str = "https://www.googleapis.com/upload/drive/v3/files";
pub const XLSX: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet";
pub const FOLDER: &str = "application/vnd.google-apps.folder";
pub const FIELDS: &str = "id,name,mimeType,modifiedTime,md5Checksum,size,webViewLink,trashed,capabilities/canEdit";
pub const RETRY_PAUSES: [f64; 3] = [10.0, 30.0, 0.0];

#[derive(Debug, thiserror::Error)]
pub enum DriveError {
    #[error("{0}")]
    Failed(String),
    /// The file was changed on Drive since this run downloaded it.
    #[error("{0}")]
    Conflict(String),
}

/// An answer that says try again: a 5xx, or Drive's rate limit (429, 403 rateLimitExceeded).
pub fn passing(status: u16, body: &str) -> bool {
    status >= 500 || status == 429 || (status == 403 && body.contains("ateLimitExceeded"))
}

/// The connection to Drive: an HTTP client and the token source.
pub struct Drive {
    http: Client,
    tokens: TokenSource,
}

/// One answer read whole (status, body), so a passing one can be told apart before it is returned.
pub struct Answer {
    pub status: u16,
    pub body: Vec<u8>,
    pub location: Option<String>,
}

impl Answer {
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
    pub fn json(&self) -> Result<Value> {
        Ok(serde_json::from_slice(&self.body)?)
    }
    pub fn ok(&self) -> bool {
        self.status < 400
    }
}

enum Try {
    Passing(Answer),
    Dropped(reqwest::Error),
    Other(anyhow::Error),
}

impl std::fmt::Display for Try {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Try::Passing(a) => write!(f, "HTTP {}", a.status),
            Try::Dropped(e) => write!(f, "{e}"),
            Try::Other(e) => write!(f, "{e}"),
        }
    }
}

fn read(r: Response) -> Result<Answer, reqwest::Error> {
    let status = r.status().as_u16();
    let location = r
        .headers()
        .get("location")
        .and_then(|v| v.to_str().ok())
        .map(String::from);
    Ok(Answer {
        status,
        body: r.bytes()?.to_vec(),
        location,
    })
}

impl Drive {
    pub fn connect() -> Result<Self> {
        Ok(Self {
            http: crate::http::client(Duration::from_secs(600))?,
            tokens: TokenSource::drive()?,
        })
    }

    pub fn is_owner(&self) -> bool {
        self.tokens.is_owner()
    }

    fn authed(&self, b: RequestBuilder) -> Result<RequestBuilder> {
        Ok(b.bearer_auth(self.tokens.token()?))
    }

    /// `send` again on a passing answer, a timeout or a dropped connection (three tries, waiting 10 and 30 s).
    /// The last answer is returned, passing or not; a last dropped connection is an error.
    pub fn with_retries(&self, what: &str, mut send: impl FnMut() -> Result<Answer>) -> Result<Answer> {
        let policy = Policy::fixed(RETRY_PAUSES.len() as u32, &RETRY_PAUSES);
        let out = retry(
            &policy,
            &format!("Drive {what}"),
            |t: &Try| matches!(t, Try::Passing(_) | Try::Dropped(_)),
            || match send() {
                Ok(a) if passing(a.status, &a.text()) => Err(Try::Passing(a)),
                Ok(a) => Ok(a),
                Err(e) => match e.downcast::<reqwest::Error>() {
                    Ok(re) if re.is_timeout() || re.is_connect() || re.is_request() || re.is_body() => {
                        Err(Try::Dropped(re))
                    }
                    Ok(re) => Err(Try::Other(re.into())),
                    Err(other) => Err(Try::Other(other)),
                },
            },
        );
        match out {
            Ok(a) | Err(Try::Passing(a)) => Ok(a),
            Err(Try::Dropped(e)) => {
                Err(DriveError::Failed(format!("Drive {what} failed {} times: {e}", RETRY_PAUSES.len())).into())
            }
            Err(Try::Other(e)) => Err(e),
        }
    }

    /// A GET, tried again by itself.
    pub fn get(&self, url: &str, query: &[(&str, &str)], timeout: u64) -> Result<Answer> {
        self.with_retries(&format!("read of {}", crate::http::short(url)), || {
            let b = self.authed(self.http.get(url).query(query).timeout(Duration::from_secs(timeout)))?;
            Ok(read(b.send()?)?)
        })
    }

    /// One write, sent once: only the callers here know when sending it twice is safe.
    fn send_once(&self, b: RequestBuilder) -> Result<Answer> {
        Ok(read(self.authed(b)?.send()?)?)
    }
}

fn check(a: Answer, what: &str) -> Result<Answer> {
    if !a.ok() {
        let body: String = a.text().chars().take(300).collect();
        return Err(DriveError::Failed(format!("Drive {what} failed: HTTP {} {body}", a.status)).into());
    }
    Ok(a)
}

fn md5_hex(bytes: &[u8]) -> String {
    let digest = Md5::digest(bytes);
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

fn write_file(dest: &Path, body: &[u8]) -> Result<()> {
    if let Some(dir) = dest.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(dest, body)?;
    Ok(())
}

/// One workbook on Drive, updated in place (same id, same link; Drive keeps the old versions).
pub struct DriveFile<'a> {
    pub file_id: String,
    drive: &'a Drive,
    pub meta: Value,
}

impl<'a> DriveFile<'a> {
    pub fn new(drive: &'a Drive, file_id: &str) -> Self {
        Self {
            file_id: file_id.to_string(),
            drive,
            meta: Value::Null,
        }
    }

    fn checked(&self, a: Answer, what: &str) -> Result<Answer> {
        if a.status == 404 {
            bail!(DriveError::Failed(format!(
                "Drive file {} not found - is it shared with the service account?",
                self.file_id
            )));
        }
        check(a, what)
    }

    pub fn metadata(&self) -> Result<Value> {
        let url = format!("{API}/{}", self.file_id);
        self.checked(
            self.drive
                .get(&url, &[("fields", FIELDS), ("supportsAllDrives", "true")], 60)?,
            "metadata",
        )?
        .json()
    }

    pub fn name(&self) -> String {
        self.meta["name"].as_str().unwrap_or(&self.file_id).to_string()
    }

    /// The xlsx file into `dest`; `need_edit` checks the account may write it back.
    pub fn download(&mut self, dest: &Path, need_edit: bool) -> Result<PathBuf> {
        self.meta = self.metadata()?;
        let mime = self.meta["mimeType"].as_str().unwrap_or("");
        if mime != XLSX {
            bail!(DriveError::Failed(format!(
                "{} is {mime}, expected an .xlsx file",
                self.name()
            )));
        }
        if need_edit && !self.meta["capabilities"]["canEdit"].as_bool().unwrap_or(false) {
            bail!(DriveError::Failed(format!(
                "Service account can read but not edit {} - share it as Editor",
                self.name()
            )));
        }
        let url = format!("{API}/{}", self.file_id);
        let a = self.checked(
            self.drive
                .get(&url, &[("alt", "media"), ("supportsAllDrives", "true")], 300)?,
            "download",
        )?;
        write_file(dest, &a.body)?;
        eprintln!("INFO Downloaded {} from Drive ({} bytes)", self.name(), a.body.len());
        Ok(dest.to_path_buf())
    }

    /// Replace the file's content. Refuses when someone changed it since [`Self::download`].
    pub fn upload(&mut self, src: &Path) -> Result<()> {
        if !crate::wire::live_on() {
            bail!(crate::wire::SwitchOff(format!("Drive upload of {}", self.name())));
        }
        if self.meta.is_null() {
            bail!(DriveError::Failed(format!(
                "{}: download() it before upload(), so a change made on Drive during the run is never overwritten",
                self.name()
            )));
        }
        let body = std::fs::read(src)?;
        let mine = md5_hex(&body);
        let before = self.meta["md5Checksum"].as_str().unwrap_or("").to_string();
        let url = format!("{UPLOAD}/{}", self.file_id);
        let a = self.drive.with_retries(&format!("upload of {}", self.name()), || {
            // checked before every try; a 5xx can still have saved the file: our own content there means done
            let now = self.metadata()?;
            let theirs = now["md5Checksum"].as_str().unwrap_or("");
            if theirs == mine {
                return Ok(Answer {
                    status: 200,
                    body: serde_json::to_vec(&now)?,
                    location: None,
                });
            }
            if theirs != before {
                bail!(DriveError::Conflict(format!(
                    "{} was changed on Drive during the run (modified {}); not overwriting it. Run again.",
                    now["name"].as_str().unwrap_or(""),
                    now["modifiedTime"].as_str().unwrap_or("")
                )));
            }
            self.drive.send_once(
                self.drive
                    .http
                    .patch(&url)
                    .query(&[
                        ("uploadType", "media"),
                        ("supportsAllDrives", "true"),
                        ("fields", FIELDS),
                    ])
                    .header("Content-Type", XLSX)
                    .timeout(Duration::from_secs(300))
                    .body(body.clone()),
            )
        })?;
        self.meta = self.checked(a, "upload")?.json()?;
        eprintln!("INFO Uploaded {} to Drive", self.name());
        Ok(())
    }
}

/// A Drive folder: list, read and write files in it by name.
pub struct DriveFolder<'a> {
    pub folder_id: String,
    drive: &'a Drive,
}

impl<'a> DriveFolder<'a> {
    pub fn new(drive: &'a Drive, folder_id: &str) -> Self {
        Self {
            folder_id: folder_id.to_string(),
            drive,
        }
    }

    /// name -> {id, name, mimeType, modifiedTime, md5Checksum} of what is directly in this folder.
    pub fn children(&self) -> Result<BTreeMap<String, Value>> {
        let mut out = BTreeMap::new();
        let mut token = String::new();
        let q = format!("'{}' in parents and trashed=false", self.folder_id);
        loop {
            let mut query = vec![
                ("q", q.as_str()),
                ("pageSize", "1000"),
                (
                    "fields",
                    "nextPageToken,files(id,name,mimeType,modifiedTime,md5Checksum)",
                ),
                ("supportsAllDrives", "true"),
                ("includeItemsFromAllDrives", "true"),
            ];
            if !token.is_empty() {
                query.push(("pageToken", token.as_str()));
            }
            let data = check(self.drive.get(API, &query, 60)?, "folder listing")?.json()?;
            for f in data["files"].as_array().into_iter().flatten() {
                if let Some(name) = f["name"].as_str() {
                    out.insert(name.to_string(), f.clone());
                }
            }
            match data["nextPageToken"].as_str() {
                Some(t) if !t.is_empty() => token = t.to_string(),
                _ => return Ok(out),
            }
        }
    }

    pub fn subfolder(&self, name: &str, create: bool) -> Result<Option<DriveFolder<'a>>> {
        if let Some(found) = self.children()?.get(name)
            && found["mimeType"] == FOLDER
        {
            return Ok(Some(DriveFolder::new(self.drive, found["id"].as_str().unwrap_or(""))));
        }
        if !create {
            return Ok(None);
        }
        if !crate::wire::live_on() {
            bail!(crate::wire::SwitchOff(format!("Drive folder {name} not made")));
        }

        let b = self
            .drive
            .http
            .post(API)
            .query(&[("supportsAllDrives", "true"), ("fields", "id")])
            .json(&json!({
                "name": name, "mimeType": FOLDER, "parents": [self.folder_id],
            }));
        let made = check(self.drive.send_once(b)?, "folder create")?.json()?;
        eprintln!("INFO Created Drive folder {name}");
        Ok(Some(DriveFolder::new(
            self.drive,
            made["id"].as_str().ok_or_else(|| anyhow!("no id"))?,
        )))
    }

    /// The named file into `dest`; None when the folder has no such file.
    pub fn download(&self, name: &str, dest: &Path) -> Result<Option<PathBuf>> {
        let Some(found) = self.children()?.remove(name).filter(|f| f["mimeType"] != FOLDER) else {
            return Ok(None);
        };
        let url = format!("{API}/{}", found["id"].as_str().unwrap_or(""));
        let a = check(
            self.drive
                .get(&url, &[("alt", "media"), ("supportsAllDrives", "true")], 600)?,
            "download",
        )?;
        write_file(dest, &a.body)?;
        eprintln!("INFO Downloaded {name} from Drive ({} bytes)", a.body.len());
        Ok(Some(dest.to_path_buf()))
    }

    /// Upload `src` under its own name: the file of that name is replaced (same id), else created. Creating needs
    /// the owner's OAuth token (a service account has no storage in a personal Drive).
    pub fn put(&self, src: &Path, mime: &str) -> Result<String> {
        if !crate::wire::live_on() {
            bail!(crate::wire::SwitchOff(format!("Drive upload of {}", src.display())));
        }
        let name = src
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| anyhow!("{} has no name", src.display()))?;
        let found = self.children()?.remove(name);
        if found.is_none() && !self.drive.is_owner() {
            bail!(DriveError::Failed(format!(
                "{name} cannot be created on Drive: GOOGLE_OAUTH_CLIENT_ID / _SECRET / _REFRESH_TOKEN not set"
            )));
        }
        let file_id = found.and_then(|f| f["id"].as_str().map(String::from));
        let body = std::fs::read(src)?;
        let params = [
            ("uploadType", "resumable"),
            ("supportsAllDrives", "true"),
            ("fields", "id"),
        ];
        let mut tries = 0;
        let a = self.drive.with_retries(&format!("upload of {name}"), || {
            let mut target = file_id.clone();
            if target.is_none() && tries > 0 {
                // the try that failed may still have created the file: never a second one
                target = self
                    .children()?
                    .remove(name)
                    .and_then(|f| f["id"].as_str().map(String::from));
            }
            tries += 1;
            let start = match &target {
                Some(id) => self.drive.http.patch(format!("{UPLOAD}/{id}")).json(&json!({})),
                None => self
                    .drive
                    .http
                    .post(UPLOAD)
                    .json(&json!({"name": name, "parents": [self.folder_id]})),
            };
            let started = self.drive.send_once(
                start
                    .query(&params)
                    .header("X-Upload-Content-Type", mime)
                    .timeout(Duration::from_secs(60)),
            )?;
            if !started.ok() {
                return Ok(started);
            }
            let session = started
                .location
                .ok_or_else(|| anyhow!("Drive gave no upload address"))?;
            self.drive.send_once(
                self.drive
                    .http
                    .put(session)
                    .header("Content-Type", mime)
                    .timeout(Duration::from_secs(900))
                    .body(body.clone()),
            )
        })?;
        eprintln!("INFO Uploaded {name} to Drive");
        Ok(check(a, &format!("upload of {name}"))?.json()?["id"]
            .as_str()
            .unwrap_or("")
            .to_string())
    }
}

/// AGENT WORK (`AGENT_WORK_FOLDER_ID`), or a folder under it by name; None when one is missing and `create` is false.
pub fn agent_folder<'a>(drive: &'a Drive, names: &[&str], create: bool) -> Result<Option<DriveFolder<'a>>> {
    let mut folder = DriveFolder::new(drive, &crate::config::agent_work_id()?);
    for name in names {
        match folder.subfolder(name, create)? {
            Some(f) => folder = f,
            None => return Ok(None),
        }
    }
    Ok(Some(folder))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passing_answers() {
        assert!(passing(502, ""));
        assert!(passing(429, ""));
        assert!(passing(403, r#"{"reason":"userRateLimitExceeded"}"#));
        assert!(!passing(403, "forbidden"));
        assert!(!passing(404, ""));
    }

    #[test]
    fn md5_matches_drive() {
        assert_eq!(md5_hex(b"abc"), "900150983cd24fb0d6963f7d28e17f72");
    }
}
