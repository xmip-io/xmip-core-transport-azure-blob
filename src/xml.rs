//! The little XML the Blob service speaks: a listing naming blobs with their
//! `Etag`s, an error naming a code.
//!
//! Written by hand, both documents flat; read back by the
//! estate's flat scan (`codec::xml`), which is a scan, not a tree, because the one
//! question either side asks is the text of an element by its name.

use codec::xml::escape;
use transport::listed::Listing;

/// How an `EnumerationResults` names a blob: each `<Blob>`'s name with the
/// `Etag` in its `<Properties>`, the stamp that changes whenever it is
/// written again; an account with a hierarchical namespace lists its folders
/// too, each saying so; read by the capability's one listing scan.
pub const BLOBS: Listing = Listing {
    entry: "Blob",
    name: "Name",
    stamp: "Etag",
    modified: "Last-Modified",
    folder: Some(("ResourceType", "directory")),
    next: "NextMarker",
};

/// When every blob the service's side here holds was written, as the service
/// writes a moment: it keeps no time of its own.
pub const WRITTEN: &str = "Sun, 04 Oct 2026 08:00:00 GMT";

/// An `EnumerationResults` naming `blobs` — each a name with its `Etag` —
/// under `prefix` in `container`, and where there are more, `next`, the
/// marker they are asked by.
#[must_use]
pub fn listing(
    container: &str,
    prefix: &str,
    blobs: &[(String, String)],
    next: Option<&str>,
) -> String {
    let mut out = String::from(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?><EnumerationResults ContainerName=\"",
    );
    out.push_str(&escape(container));
    out.push_str("\"><Prefix>");
    out.push_str(&escape(prefix));
    out.push_str("</Prefix><Blobs>");
    for (blob, tag) in blobs {
        out.push_str("<Blob><Name>");
        out.push_str(&escape(blob));
        out.push_str("</Name><Properties><Etag>");
        out.push_str(&escape(tag));
        out.push_str("</Etag><Last-Modified>");
        out.push_str(WRITTEN);
        out.push_str("</Last-Modified></Properties></Blob>");
    }
    out.push_str("</Blobs><NextMarker>");
    out.push_str(&escape(next.unwrap_or_default()));
    out.push_str("</NextMarker></EnumerationResults>");
    out
}

/// An `Error` naming `code`.
#[must_use]
pub fn error(code: &str, message: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\
         <Error><Code>{}</Code><Message>{}</Message></Error>",
        escape(code),
        escape(message)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use codec::xml::{text, texts};

    #[test]
    fn a_listing_names_its_blobs_and_etags_back_with_entities_intact() {
        let held = vec![
            ("in/a&b.edi".to_string(), "0x1".to_string()),
            ("in/<c>.edi".to_string(), "0x2".to_string()),
        ];
        let xml = listing("orders", "in/", &held, Some("in/<c>.edi"));
        assert!(xml.contains("<Name>in/a&amp;b.edi</Name><Properties><Etag>0x1</Etag>"));
        let (blobs, next) = BLOBS.page(&xml).expect("read");
        let held: Vec<_> = (held.into_iter())
            .map(|(name, stamp)| transport::listed::Entry::new(name, stamp, Some(WRITTEN)))
            .collect();
        assert_eq!(blobs, held);
        assert_eq!(next.as_deref(), Some("in/<c>.edi"));
        assert_eq!(text(&xml, "Prefix").expect("read").as_deref(), Some("in/"));
        assert_eq!(texts(&xml, "Absent").expect("read"), [] as [String; 0]);
        BLOBS
            .objects("<Blob><Name>unclosed")
            .expect_err("a listing cut short is not all there is");
        let untagged = BLOBS
            .objects("<Blob><Name>b</Name><Properties /></Blob>")
            .expect_err("no Etag");
        assert!(untagged.message.contains("Etag"), "{untagged}");
    }

    #[test]
    fn an_error_names_its_code() {
        let xml = error("AuthenticationFailed", "Server failed to authenticate");
        assert_eq!(
            text(&xml, "Code").expect("read").as_deref(),
            Some("AuthenticationFailed")
        );
        assert_eq!(text(&xml, "Absent").expect("read"), None);
    }
}
