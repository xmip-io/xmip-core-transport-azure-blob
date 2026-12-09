//! The transport as its own far end (ADR-0051): the session stands at the
//! endpoint's authority as the Blob service and takes the one put.

use net::Endpoint;
use transport::error::Result;
use transport::listening::{self, Served};
use transport::loopback::{FarEnd, LOOPBACK_TIMEOUT, Loopback};
use transport::{ArrivalIdentity, Configured, Transport, socket};

use crate::{AzureBlobTransport, Event};

/// What the loopback pair agrees on: one account, one container, one blob
/// put there.
const LOOPBACK_ACCOUNT: &str = "probe";
const LOOPBACK_CONTAINER: &str = "probe";
const LOOPBACK_BLOB: &str = "probe.bin";

impl AzureBlobTransport {
    /// Both ends on this machine: an ephemeral local port, one account, the
    /// loopback timeout. The far end takes every request until it is handed
    /// what admits one ([`Self::admitting`]), and the near end signs only
    /// where it presents an identity.
    #[must_use]
    pub fn loopback() -> Self {
        Self::new("http://127.0.0.1:0", LOOPBACK_ACCOUNT, LOOPBACK_CONTAINER)
            .timing_out_after(LOOPBACK_TIMEOUT)
    }
}

impl Loopback for AzureBlobTransport {
    fn arrival_identity(&self) -> ArrivalIdentity {
        ArrivalIdentity::Unnamed(
            "a blob names no sender: the container it was taken from is in its origin",
        )
    }

    /// A bound session waiting for its one store. The Blob service opens a
    /// connection per call, so the session serves one request at a time
    /// until one stored.
    fn far_end(&self) -> Result<Box<dyn FarEnd>> {
        let mut session = self.session();
        let bound = socket::bind_tcp(&Endpoint::parse(&self.endpoint)?.address())?;
        Ok(listening::serving_until_taken(bound, move |listener| {
            Ok(match session.serve_one(listener)? {
                Event::Stored(arrived) => Served::Taken(arrived),
                Event::Refused(code) => Served::Refused(code),
                _ => Served::Next,
            })
        }))
    }

    /// Put the payload as one block blob, from a fresh near end signing as
    /// this transport does, at the endpoint on `address`.
    fn send_to(&self, address: &str, payload: &[u8]) -> Result<()> {
        let near = Self {
            endpoint: format!("http://{address}"),
            ..self.clone()
        };
        near.send(LOOPBACK_BLOB, payload)
    }
}
