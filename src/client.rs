//! Xmip's side: the calls a Location and an archive make, each one signed
//! request over one connection.
//!
//! The endpoint carries the account — `https://account.blob.core.windows.net`
//! at Azure, `http://127.0.0.1:10000` for Azurite or a test — and the
//! path names the container and the blob under it.
//!
//! A receive gets and deletes a blob only as it was listed: Get Blob and
//! Delete Blob carry `If-Match` with the `Etag` the listing gave, and the
//! service answers 412 `ConditionNotMet` where the blob was written again
//! since and 404 `BlobNotFound` where it is gone. A receive's claim and an
//! archive write a blob only where none lies: Put Blob carries
//! `If-None-Match: *`, which the
//! conditional-header tables answer with 412 where a blob is there and the
//! service with 409 `BlobAlreadyExists`. Microsoft's sources are pages of
//! <https://learn.microsoft.com/en-us/rest/api/storageservices/>:
//! `specifying-conditional-headers-for-blob-service-operations`,
//! `get-blob`, `delete-blob`, `put-blob` and `blob-service-error-codes`.
//! Shared Key signs both headers.
//!
//! Each request is signed by the identity the Location presents, its
//! presenter Shared Key's module (xmip-core-identity-azure-shared-key,
//! handed in by the build), through `http::signed`: dated and naming its
//! version (`azure::signing::dated`), then signed under no scope. Until
//! 2026-12-04 the signer was `azure::shared_key`, both sides.

use std::borrow::Cow;
use std::time::Duration;

use transport::error::{Result, protocol_error};
use transport::listed::{AsListed, Buckets, Entry, followed};
use transport::{Outgoing, Presenting};

use codec::percent::encode;
use http::endpoint::{Body, Connections, Offer};
use http::signed::Signer;
use http::status;
use net::Endpoint;
use net::http::{Request, Response};

#[derive(Debug)]
pub struct Client {
    endpoint: Endpoint,
    signer: Signer,
    timeout: Option<Duration>,
    /// The connections kept to the service, shared with the transport
    /// that made this client.
    connections: Connections,
}

impl Client {
    /// Speak to the Blob endpoint at `endpoint` — `http://host:port` or
    /// `https://host:port` — as `account`, each request signed by the
    /// identity `presenting` holds, its secret read as it is made; unsigned
    /// where it is handed none.
    ///
    /// # Errors
    /// Where `endpoint` is not an HTTP URL.
    pub fn new(endpoint: &str, account: &str, presenting: Option<Presenting>) -> Result<Self> {
        let endpoint = Endpoint::parse(endpoint)?;
        Ok(Self {
            signer: Signer::new(presenting, account, &endpoint, "azure-blob"),
            endpoint,
            timeout: None,
            connections: Connections::new(),
        })
    }

    /// Give up on an endpoint that stops answering after `timeout`; wait
    /// as long as the connection does where it is `None`.
    #[must_use]
    pub const fn timing_out_after(mut self, timeout: Option<Duration>) -> Self {
        self.timeout = timeout;
        self
    }

    /// Keep connections among `connections`, which the transport holds
    /// across every client it makes.
    #[must_use]
    pub fn sharing(mut self, connections: Connections) -> Self {
        self.connections = connections;
        self
    }

    /// The blobs under `prefix` in `container`, each with its `Etag`, five
    /// thousand an answer at most, each answer after the first asked by the
    /// `NextMarker` of the one before.
    ///
    /// # Errors
    /// Where the endpoint refused, could not be reached, or did not answer
    /// with a listing naming each blob's `Etag`.
    pub fn list(&self, container: &str, prefix: &str) -> Result<Vec<Entry>> {
        followed(|marker| {
            let mut request = Request::new("GET", format!("/{}", encode(container, false)))
                .query("restype", "container")
                .query("comp", "list")
                .query("prefix", prefix);
            if let Some(marker) = marker {
                request = request.query("marker", marker);
            }
            crate::xml::BLOBS.page(self.call(request)?.text()?)
        })
    }

    /// The blob at `blob` in `container`, or none where there is none.
    ///
    /// # Errors
    /// Where the endpoint refused or could not be reached.
    pub fn get(&self, container: &str, blob: &str) -> Result<Option<Vec<u8>>> {
        let answer = self.exchange(Request::new("GET", path(container, blob)))?;
        if coded(&answer, 404, "BlobNotFound") {
            return Ok(None);
        }
        Ok(Some(judge(answer)?.body))
    }

    /// Store `body` as the block blob at `blob` in `container`, over any
    /// blob already there, written as it is read: Shared Key signs its
    /// length, never its bytes, so nothing of it is held to sign it.
    ///
    /// # Errors
    /// Where the endpoint refused or could not be reached, or `body` could
    /// not be read.
    pub fn put(&self, container: &str, blob: &str, body: &dyn Body) -> Result<()> {
        judge(self.exchange_from(block_blob(container, blob), body)?).map(|_| ())
    }

    /// Delete the blob at `blob` in `container` as long as it bears `etag`,
    /// the `Etag` its listing gave it: Delete Blob with `If-Match`. One
    /// written again or deleted since is [`AsListed::Changed`], and nothing
    /// is deleted.
    ///
    /// # Errors
    /// Where the endpoint refused or could not be reached.
    pub fn delete_as_listed(
        &self,
        container: &str,
        blob: &str,
        etag: &str,
    ) -> Result<AsListed<()>> {
        let request =
            Request::new("DELETE", path(container, blob)).header("If-Match", &quoted(etag));
        Ok(as_listed(self.exchange(request)?)?.map(|_| ()))
    }

    /// Store `bytes` as the block blob at `blob` in `container` where no
    /// blob lies, never over one: Put Blob with `If-None-Match: *`. The
    /// `ETag` it was stored with, or `None` where a blob was there, which
    /// is left as it was.
    ///
    /// # Errors
    /// Where the endpoint refused or could not be reached, or stored it
    /// without saying its `ETag`.
    pub fn put_new(&self, container: &str, blob: &str, bytes: &[u8]) -> Result<Option<String>> {
        let request = block_blob(container, blob).header("If-None-Match", "*");
        created(self.exchange_from(request, &Outgoing::held(bytes))?)
    }

    fn call(&self, request: Request) -> Result<Response> {
        judge(self.exchange(request)?)
    }

    /// `request` signed and sent, its answer as it came.
    fn exchange(&self, mut request: Request) -> Result<Response> {
        let body = std::mem::take(&mut request.body);
        self.exchange_from(request, &Outgoing::held(&body))
    }

    /// `request`'s head signed for `body`'s length and sent, `body` written
    /// after it as it is read, and its answer as it came.
    ///
    /// # Errors
    /// What the identity's presenter refuses, and where the endpoint
    /// refused or could not be reached.
    fn exchange_from(&self, request: Request, body: &dyn Body) -> Result<Response> {
        let dated =
            azure::signing::dated(request.header(codec::header::HOST, &self.endpoint.authority()));
        let signed = self.signer.sign("", dated, body.length())?;
        self.connections
            .exchange_from(&self.endpoint, self.timeout, Offer::Http11, &signed, body)
    }
}

/// A receive's calls on a container, the container named in each: what the
/// capability's `listed::Bucket` asks. The listing, the delete and the
/// claim's put are [`Client::list`], [`Client::delete_as_listed`] and
/// [`Client::put_new`], which the archive calls too.
impl Buckets for Client {
    fn list(&self, container: &str, prefix: &str) -> Result<Vec<Entry>> {
        Self::list(self, container, prefix)
    }

    /// The blob at `blob` in `container` as long as it bears `etag`, the
    /// `Etag` its listing gave it: Get Blob with `If-Match`. One written
    /// again or deleted since is [`AsListed::Changed`], and nothing is read.
    fn get(&self, container: &str, blob: &str, etag: &str) -> Result<AsListed<Vec<u8>>> {
        let request = Request::new("GET", path(container, blob)).header("If-Match", &quoted(etag));
        Ok(as_listed(self.exchange(request)?)?.map(|answer| answer.body))
    }

    fn delete(&self, container: &str, blob: &str, etag: &str) -> Result<AsListed<()>> {
        self.delete_as_listed(container, blob, etag)
    }

    fn create(&self, container: &str, blob: &str, bytes: &[u8]) -> Result<Option<String>> {
        self.put_new(container, blob, bytes)
    }

    fn origin(&self, container: &str, blob: &str) -> String {
        crate::origin(container, blob)
    }
}

fn path(container: &str, blob: &str) -> String {
    format!("/{}/{}", encode(container, false), encode(blob, true))
}

/// A Put Blob's head, its body a block blob written after it.
fn block_blob(container: &str, blob: &str) -> Request {
    Request::new("PUT", path(container, blob))
        .header(codec::header::CONTENT_TYPE, codec::mime::OCTET_STREAM)
        .header("x-ms-blob-type", "BlockBlob")
}

/// An `Etag` as `If-Match` carries it: quoted, as the service writes it in
/// a header since version 2011-08-18, where a listing gave it bare. One
/// already quoted is lent as it is.
fn quoted(etag: &str) -> Cow<'_, str> {
    if etag.starts_with('"') {
        Cow::Borrowed(etag)
    } else {
        Cow::Owned(format!("\"{etag}\""))
    }
}

/// A conditional get's or delete's answer: 412 `ConditionNotMet`, written
/// again since, and 404 `BlobNotFound`, gone since, are
/// [`AsListed::Changed`]; anything else is judged. Another 412 — a lease's
/// — or another 404 — a container's — is the failure it is.
fn as_listed(answer: Response) -> Result<AsListed<Response>> {
    if coded(&answer, 412, "ConditionNotMet") || coded(&answer, 404, "BlobNotFound") {
        return Ok(AsListed::Changed);
    }
    judge(answer).map(AsListed::Held)
}

/// A create's answer: the `ETag` it stored the blob with. 412
/// `ConditionNotMet`, as the conditional-header tables have it, and 409
/// `BlobAlreadyExists`, as the service answers, both say a blob was there.
fn created(answer: Response) -> Result<Option<String>> {
    if coded(&answer, 412, "ConditionNotMet") || coded(&answer, 409, "BlobAlreadyExists") {
        return Ok(None);
    }
    let stored = judge(answer)?;
    let etag = stored.header_value(codec::header::ETAG).map(str::to_string);
    etag.map(Some)
        .ok_or_else(|| protocol_error("the Blob service stored a blob without saying its ETag"))
}

/// Whether `answer` is `status` with `code` in its body. The status is
/// asked first, so a blob's own bytes are never scanned for a code.
fn coded(answer: &Response, status: u16, code: &str) -> bool {
    answer.status == status && error_code(answer) == code
}

/// The code the service put in an error's body; empty where there is none.
fn error_code(answer: &Response) -> String {
    status::element(answer, "Code")
}

/// A 2xx answer as it is; anything else as a failure naming the status and
/// the code the service put in the body, retryable where HTTP or the
/// service says come back.
fn judge(response: Response) -> Result<Response> {
    status::judge("the Blob service", response, error_code, |code| {
        code == "ServerBusy"
    })
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use transport::in_memory::{Event, PAGE};

    use super::*;
    use crate::session::Session;
    use crate::xml::WRITTEN;
    use azure::signing::SHARED_KEY;
    use std::assert_matches;
    use transport::secured::Kept;
    use transport::socket;

    /// The account key the Location's secret holds, presented by the
    /// capability's stand-in, never the mechanism's module (ADR-0068).
    fn presenting() -> (Presenting, String) {
        let key = Kept::drawn();
        let kept = Arc::new(Kept::default());
        kept.set("partner-x.blob", xcore::SecretKind::Password, &key);
        (kept.presenting_in("partner-x.blob", SHARED_KEY), key)
    }

    #[test]
    fn the_calls_reach_a_session_and_come_back_shaped_as_azure_shapes_them() {
        let (listener, address) = socket::bind_tcp("127.0.0.1:0").expect("bind");
        let (presenting, key) = presenting();
        let admit = http::fixture::admitting(SHARED_KEY[0], "acct", &key);
        let session = Session::new(Some(admit)).timing_out_after(Some(Duration::from_secs(2)));
        let far_end = http::fixture::serving(session, listener, 8, Session::serve_one);
        let client = Client::new(&format!("http://{address}"), "acct", Some(presenting))
            .expect("endpoint")
            .timing_out_after(Some(Duration::from_secs(2)));
        client
            .put("orders", "in/a b.edi", &Outgoing::held(b"UNA"))
            .expect("put");
        let stored = client.put_new("orders", "out/c.edi", b"UNB").expect("put");
        assert_eq!(stored.as_deref(), Some("\"0x2\""), "its ETag");
        let there = client.put_new("orders", "out/c.edi", b"UNC").expect("put");
        assert_eq!(there, None, "one is there");
        assert_eq!(
            client.list("orders", "in/").expect("list"),
            vec![Entry::new(
                "in/a b.edi".to_string(),
                "0x1".to_string(),
                Some(WRITTEN)
            )],
            "the first blob written"
        );
        let got = Buckets::get(&client, "orders", "in/a b.edi", "0x1");
        assert_matches!(got, Ok(AsListed::Held(ref bytes)) if bytes == b"UNA");
        let deleted = client.delete_as_listed("orders", "in/a b.edi", "0x1");
        assert_matches!(deleted, Ok(AsListed::Held(())));
        assert_eq!(client.get("orders", "in/a b.edi").expect("none"), None);
        assert_eq!(
            client.get("orders", "out/c.edi").expect("one"),
            Some(b"UNB".to_vec()),
            "the first written stays"
        );
        let (session, events) = far_end.join().expect("thread");
        assert_eq!(session.blobs().len(), 1);
        assert_eq!(events[2], Event::Refused("BlobAlreadyExists".to_string()));
        assert_matches!(&events[3], Event::Listed { prefix, .. } if prefix == "in/");
        let origin = "azure-blob://orders/in/a b.edi".to_string();
        assert_eq!(events[4], Event::Retrieved(origin.clone()));
        assert_eq!(events[5], Event::Deleted(origin));
        assert_eq!(events[6], Event::Refused("BlobNotFound".to_string()));
    }

    #[test]
    fn a_listing_longer_than_one_answer_is_followed_to_its_end() {
        let (listener, address) = socket::bind_tcp("127.0.0.1:0").expect("bind");
        let names = || (0..=PAGE).map(|n| format!("in/{n:04} &.edi"));
        let held = names().map(|name| (format!("orders/{name}"), Vec::new()));
        let session = Session::new(None).with_blobs(held.collect());
        let far_end = http::fixture::serving(session, listener, 2, Session::serve_one);
        let client = Client::new(&format!("http://{address}"), "acct", None)
            .expect("endpoint")
            .timing_out_after(Some(Duration::from_secs(2)));
        let listed = client.list("orders", "in/").expect("listed");
        assert!(listed.into_iter().map(|entry| entry.name).eq(names()));
        far_end.join().expect("thread");
    }

    #[test]
    fn a_changed_blob_and_one_already_there_are_answers_and_any_other_refusal_fails() {
        let error =
            |status, code| Response::new(status).body(crate::xml::error(code, "").as_bytes());
        assert_matches!(
            as_listed(error(412, "ConditionNotMet")),
            Ok(AsListed::Changed)
        );
        assert_matches!(as_listed(error(404, "BlobNotFound")), Ok(AsListed::Changed));
        assert_matches!(as_listed(Response::new(202)), Ok(AsListed::Held(_)));
        for (status, code) in [
            (404, "ContainerNotFound"),
            (412, "LeaseIdMissing"),
            (409, "BlobAlreadyExists"),
            (403, "AuthenticationFailed"),
        ] {
            let failure = as_listed(error(status, code)).expect_err(code);
            assert!(
                failure.message.contains(&format!("{status} {code}")),
                "{failure}"
            );
        }
        let stored = created(Response::new(201).header(codec::header::ETAG, "\"0x7\""));
        assert_eq!(stored.expect("stored").as_deref(), Some("\"0x7\""));
        assert_matches!(created(Response::new(201)), Err(_), "stored, ETag unsaid");
        assert_eq!(
            created(error(409, "BlobAlreadyExists")).expect("there"),
            None
        );
        assert_eq!(created(error(412, "ConditionNotMet")).expect("there"), None);
        for (status, code) in [
            (409, "BlobImmutableDueToPolicy"),
            (412, "LeaseIdMissing"),
            (404, "ContainerNotFound"),
        ] {
            assert_matches!(created(error(status, code)), Err(_), "{code}");
        }
        assert!(
            !coded(
                &Response::new(200).body(b"<Code>BlobNotFound</Code>"),
                404,
                "BlobNotFound"
            ),
            "a blob's bytes are not an error"
        );
        assert_eq!(quoted("0x1"), "\"0x1\"");
        assert_eq!(quoted("\"0x1\""), "\"0x1\"");
    }

    #[test]
    fn a_server_failure_is_worth_repeating_and_a_client_one_is_not() {
        assert!(judge(Response::new(503)).expect_err("server").retryable);
        assert!(judge(Response::new(429)).expect_err("throttled").retryable);
        let busy = Response::new(400).body(crate::xml::error("ServerBusy", "").as_bytes());
        assert!(judge(busy).expect_err("busy").retryable);
        assert!(!judge(Response::new(403)).expect_err("forbidden").retryable);
        assert_matches!(Client::new("orders.local", "acct", None), Err(_));
    }
}
