//! The container a Receive Location takes blobs from, as the capability's
//! one object-store receive and claim reach it (`transport::listed`):
//! listed under the Location's prefix, each blob got and deleted as it was
//! listed (`If-Match`), and its claim, `<name>.xmip-claim`, put only where
//! none lies (Put Blob with `If-None-Match: *`, ADR-0024, amendment
//! 2026-11-20). Not a blob lease: a lease locks the blob against its
//! producer's own writes and deletes while it is held.

use std::sync::Arc;

use transport::claim::{Artifact, Claimed, ResourceClaim};
use transport::error::Result;
use transport::listed::{Bucket, Store};

use crate::AzureBlobTransport;

impl AzureBlobTransport {
    /// The container this transport receives from, under its prefix,
    /// through a client of its own (`Client`'s `listed::Buckets`).
    ///
    /// # Errors
    /// Where the endpoint is not an HTTP URL, or the key is not base64.
    pub fn container(&self) -> Result<Arc<dyn Store>> {
        Ok(Arc::new(Bucket::new(
            self.client()?,
            self.container.clone(),
            self.prefix.clone(),
        )))
    }
}

/// One blob claimed by its address, `azure-blob://container/blob`, as a
/// receive claims it.
impl ResourceClaim for AzureBlobTransport {
    fn is_available(&self, artifact: &Artifact) -> Result<bool> {
        self.claims.is_available(&*self.container()?, artifact)
    }

    fn claim(&self, artifact: &Artifact) -> Result<Claimed> {
        self.claims.claim(&*self.container()?, artifact)
    }

    fn release(&self, claimed: Claimed) -> Result<()> {
        self.claims.release(&*self.container()?, &claimed)
    }
}
