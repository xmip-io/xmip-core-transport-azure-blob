# xmip-core-transport-azure-blob

Azure Blob Storage transport, over the Blob REST API signed by Shared Key: one blob is one Stream, its name kept beside it. A Receive Location lists a prefix, gets each blob as the runtime first reads it, and deletes it once the runtime accepts it; a Send Location puts each Message as a block blob under its prefix. A container and a prefix are a Location. A technology of [xmip-core-transport](https://github.com/xmip-io/xmip-core-transport).

What a Shared Key request carries, `x-ms-date` and `x-ms-version`, comes from [xmip-core-transport-azure](https://github.com/xmip-io/xmip-core-transport-azure), where every Azure technology shares what Azure speaks over HTTP (ADR-0044, amendment 2026-09-24); the endpoint, HTTP itself and the judgment of an answer from [xmip-core-transport-http](https://github.com/xmip-io/xmip-core-transport-http). Requests go on connections kept between them (`http::endpoint::Connections`, offering HTTP/1.1). The origin URI is `azure-blob://container/blob` (`origin`).

## One node receives a blob

Several nodes may list one container; each blob is received by one of them (ADR-0024, amendment 2026-11-20). A receive claims each blob it hands over by a Put Blob of `<name>.xmip-claim` beside it with `If-None-Match: *` (`Client::put_new`), which the service performs "only if the resource doesn't exist, and fail[s] the operation if it does exist" ([conditional headers](https://learn.microsoft.com/en-us/rest/api/storageservices/specifying-conditional-headers-for-blob-service-operations)). The claim holds the claimed name the file family records, the blob's name, the node's location, which start of it claimed and the time in nanoseconds; a blob whose claim is listed is passed over without a request, and one whose put the service refuses is passed over. The sequence is the capability's, written once (`transport::listed::Claims`); this crate implements only the container's calls (`Client`'s `transport::listed::Buckets`, which `transport::listed::Bucket` asks).

The claim is deleted with `If-Match` its own `ETag` however the cycle ends, after the blob on Accepted and alone on Refused and Failed; one the service does not answer is deleted at the next listing. A node that starts again (`Configured::on_node`) reads each claim listed at its first receive that reaches the service and deletes every one an earlier start of the node holds, never one of its own start, whichever of its Locations made it (ADR-0024, amendment 2026-11-22); another node's claim is left whatever its age, so a node gone for good leaves its blobs claimed and in place. Not a blob lease: [Lease Blob](https://learn.microsoft.com/en-us/rest/api/storageservices/lease-blob) "creates and manages a lock on a blob for write and delete operations", so a producer could not write the blob again while Xmip held it, and a lease lasts 15 to 60 seconds or forever, to be renewed through a long cycle or broken after a death. Per object the claim costs one conditional Put Blob at the listing and one Delete Blob at its verdict, and the Location's account key needs write for it. `Transport::claims` answers the same claim for one blob by its address.

## Acknowledgement

A receive deletes nothing and gets nothing: it lists the prefix, and each blob's `GET` is made when the runtime first reads its body (`transport::listed::Claims::listed`, the capability's one object-store receive, over `transport::body::fetched`), whole (`net::http` reads a response body whole), so a receive that lists a hundred blobs holds none of them in memory. Every blob stays in the container until the runtime gives its verdict after the whole receive cycle (runtime-model section 5):

- **Accepted** deletes the blob.
- **Refused** leaves it where it lies: a refusal is not a consumption, and a Stream refused at a transport gate was never written to the Ledger, so the blob is the only copy. This Location does not receive it again while its `Etag` is unchanged (`transport::Refused`, which the listing is sifted through; the client lists each blob with the `Etag` in its `Properties`, read by the capability's one listing scan, `transport::listed::Listing`); one written again under its name has another `Etag` and is a new arrival. The memory is the node process's: a node started again receives a refused blob once more, refuses it once more, and remembers it from then on.
- **Failed** leaves it for the next receive, which lists and gets it once more.

No lease is taken, so none is released. A crash before the verdict leaves the blob too, claimed until its node starts again: at least once, never a loss.

The get and the delete hold to the blob as it was listed (ADR-0024, amendment 2026-11-19): each carries `If-Match` with the `Etag` the listing gave, quoted. A blob written again between the listing and the first read answers the get 412 `ConditionNotMet`, or 404 `BlobNotFound` where it was deleted, and is not read under the old `Etag`: the read fails, the cycle fails, nothing is deleted, and the next listing takes it as a new arrival. A blob written again between the read and the acceptance answers the delete the same way and stays for the next listing, and the acceptance is told done. Any other 412 or 404, a lease's or a container's, is the failure it is. The condition rides on the calls the receive made already, so it adds no request.

A receive's claim and an archive write with `Client::put_new`: Put Blob with `If-None-Match: *`, which never writes over a blob already there, and hands back the `ETag` it stored. The conditional-header tables answer it 412 where one is there, the service 409 `BlobAlreadyExists`; both say "there", and the blob is left as it was. A send still puts over what lies at its target. Microsoft's sources: [conditional headers](https://learn.microsoft.com/en-us/rest/api/storageservices/specifying-conditional-headers-for-blob-service-operations), [Get Blob](https://learn.microsoft.com/en-us/rest/api/storageservices/get-blob), [Delete Blob](https://learn.microsoft.com/en-us/rest/api/storageservices/delete-blob), [Put Blob](https://learn.microsoft.com/en-us/rest/api/storageservices/put-blob), [error codes](https://learn.microsoft.com/en-us/rest/api/storageservices/blob-service-error-codes). Shared Key signs `If-Match` and `If-None-Match` among its standard headers. The session, the far end a test binds, holds every request to the condition it carries as the service does.

## What a send writes

A Send Location's address is the endpoint alone, and every send names the empty target (`Configured::own_target` is `transport::destination::OWN`): the container its `container` setting names. Each Message is put there as one block blob, its name the Location's `prefix` and the name the file family names a file by, written once in the transport capability (`transport::file_name::Naming::placed`; ADR-0024, amendment 2026-12-02): the name the Message was received under, `file.name` in its context; where it carries none, the Send Location's `name` pattern, `{message}` in it the Message's identifier; or the identifier alone. A name naming a path (`..`, `sub/order.edi`) is refused in words, permanently, and nothing is put; the blob's name is percent-encoded on the wire as every name is (`codec::percent`). A blob already of the name is written over: two Messages received under one name leave the last one's blob. A test or a tool that sends bytes it holds names the blob itself, a name alone (its folder kept, `in/order.edi`) or `azure-blob://container/blob`; a name without a folder is put under the prefix.

Put Blob writes the Message as it is read from Xmip Storage (`Transport::sending` says `Streamed`): Shared Key signs the body's length, never its bytes (`http::signed::Signer::sign`, handed the length), so the request is signed before its first byte and its body written a piece at a time on the http technology's kept connection (`endpoint::Connections::exchange_from`, `Client::put`), never gathered; the runtime's byte budget for sends charges it six chunks, not the Message (open problem 38; ADR-0018, amendment 2026-12-02). `tests/bounded.rs` puts 16 MiB to a far end that digests it as it comes, the process holding under a mebibyte meanwhile.

```toml
[[send_locations]]
name = "Billing"
address = "azure-blob://https://billing.blob.core.windows.net"
[send_locations.settings]
account = "billing"
container = "orders"
prefix = "out/"                  # out/order-1001.edi, for order-1001.edi dropped in
name = "order-{message}.edi"     # out/order-<identifier>.edi, for one received otherwise
```

## Security

- **The wire.** On receive and on send, Xmip's TLS (Transport Layer Security), [xmip-core-library-tls](https://github.com/xmip-io/xmip-core-library-tls), where the endpoint is `https://`, through the http technology's, which the `tls` feature turns on and the service links; an `http://` endpoint, Azurite's or a test's, is in the clear.
- **What it presents.** A Shared Key signature on every request, a send and a receive's listing, get, claim and delete alike, in `Authorization` (`Configured::FRAMES`, `azure::signing::FRAMES`), signed as the storage account its `account` setting names. The identity is the Location's own `secret`, the account key in base64 as the portal shows it (`Configured::OWN`, `azure::signing::SHARED_KEY`), or a Party's (ADR-0019 clause 3). The key is read at each request, so one set again reaches the next request without a restart (ADR-0019, amendment 2026-10-29; ADR-0015, amendment 2026-11-25). Nothing here computes a signature: [xmip-core-authenticate-azure-shared-key](https://github.com/xmip-io/xmip-core-authenticate-azure-shared-key), which the service links with this technology, makes it through `http::signed` (ADR-0068, amendment 2026-12-04; the owner, 2026-12-04: *Each authentication should be in its module aka repo*). A Location handed no identity sends unsigned.
- **The far end** (`Session`) admits each request through the `transport::admit::Admit` it is handed (`AzureBlobTransport::admitting`), answering a refusal `403 AuthenticationFailed`, and checks no signature itself; one handed none takes every request. This crate's tests sign and admit by stand-ins (`transport::stand_in`, `http::fixture::admitting`); the signature is tested in its module.
- **Not spoken yet.** Nothing the service's protocol defines (open problem 278).

## The declaration

`src/declaration.rs` declares the settings and the scheme, `azure-blob`, which `Configured` reads; the crate builds with its `declaration` feature alone, as the capability's guide says: [The declaration](https://github.com/xmip-io/xmip-core-transport/blob/main/doc/adding-a-transport.md#the-declaration). It takes nothing of the Azure crate's declaration, since a Location signs as its own `account`, and `name` is the capability's pattern (`transport::file_name::PATTERN`).

| setting | side | default | what it sets |
| --- | --- | --- | --- |
| `account` | both | required | the storage account requests are signed as |
| `container` | both | required | the container blobs are taken from and put in |
| `prefix` | both | optional | the name prefix received under and put under; the whole container when left out |
| `name` | send | optional | the pattern a blob is named by where the Message carries no name |
| `timeout` | both | optional | how long an endpoint that stops answering is waited on |

## Verification

The included workflow is manual-only and calls the versioned shared workflow at
`xmip-io/.github@v1`.
