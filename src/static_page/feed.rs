use encoding_rs::{Encoding, UTF_8};
use roxmltree::{Document, Node, ParsingOptions};
use serde_json::Value;
use url::Url;

use super::{Discovery, text};
use crate::model::PageManifest;

const ATOM: &str = "http://www.w3.org/2005/Atom";
const MEDIA_RSS: &str = "http://search.yahoo.com/mrss/";
const XML: &str = "http://www.w3.org/XML/1998/namespace";

pub(super) fn extract(
    url: &Url,
    bytes: &[u8],
    encoding: Option<&'static Encoding>,
) -> Result<PageManifest, String> {
    let encoding = encoding.or_else(|| xml_encoding(bytes)).unwrap_or(UTF_8);
    let (source, _, invalid) = encoding.decode(bytes);
    if invalid {
        return Err("无法读取订阅的文本编码".to_owned());
    }
    let mut output = Discovery::new(url, url.clone());
    let title = if source.trim_start().starts_with('{') {
        json(&mut output, &source)?
    } else {
        xml(&mut output, &source)?
    };
    let title = if title.is_empty() {
        url.host_str().unwrap_or("订阅资源").to_owned()
    } else {
        title
    };
    Ok(PageManifest {
        focus: crate::page_resources::Focus::Attachments,
        ..output.finish(title)
    })
}

fn xml_encoding(bytes: &[u8]) -> Option<&'static Encoding> {
    let prefix = String::from_utf8_lossy(&bytes[..bytes.len().min(256)]);
    let (declaration, _) = prefix
        .trim_start()
        .strip_prefix("<?xml")?
        .split_once("?>")?;
    let (_, value) = declaration.split_once("encoding")?;
    let value = value.trim_start().strip_prefix('=')?.trim_start();
    let quote = value
        .chars()
        .next()
        .filter(|quote| matches!(quote, '\'' | '"'))?;
    let (label, _) = value.strip_prefix(quote)?.split_once(quote)?;
    Encoding::for_label(label.as_bytes())
}

fn xml(output: &mut Discovery, source: &str) -> Result<String, String> {
    let document = Document::parse_with_options(
        source,
        ParsingOptions {
            nodes_limit: 75_000,
            ..Default::default()
        },
    )
    .map_err(|_| "订阅 XML 无效或过大")?;
    let root = document.root_element();
    let container = match (root.tag_name().namespace(), root.tag_name().name()) {
        (None, "rss") => root.children().find(|node| unqualified(*node, "channel")),
        (Some(ATOM), "feed" | "entry") => Some(root),
        _ => None,
    }
    .ok_or("无法识别订阅格式")?;
    let atom = container.tag_name().namespace() == Some(ATOM);
    let title = node_title(container, atom, 200);
    let standalone = container.has_tag_name((ATOM, "entry"));
    let entries =
        std::iter::once(container)
            .filter(|_| standalone)
            .chain(container.children().filter(|node| {
                if atom {
                    !standalone && node.has_tag_name((ATOM, "entry"))
                } else {
                    unqualified(*node, "item")
                }
            }));
    for entry in entries {
        if output.truncated {
            break;
        }
        let label = node_title(entry, atom, 180);
        for node in entry.children().filter(Node::is_element) {
            let mime = node.attribute("type").unwrap_or("");
            if !atom && unqualified(node, "enclosure") {
                xml_attachment(output, node, "url", attachment_kind(mime), &label);
            } else if atom
                && node.has_tag_name((ATOM, "link"))
                && node.attribute("rel") == Some("enclosure")
            {
                xml_attachment(output, node, "href", attachment_kind(mime), &label);
            } else if node.has_tag_name((MEDIA_RSS, "group")) {
                for media in node.children().filter(Node::is_element) {
                    media_attachment(output, media, &label);
                }
            } else {
                media_attachment(output, node, &label);
            }
        }
    }
    Ok(title)
}

fn unqualified(node: Node<'_, '_>, name: &str) -> bool {
    node.has_tag_name(name) && node.tag_name().namespace().is_none()
}

fn node_title(node: Node<'_, '_>, atom: bool, limit: usize) -> String {
    node.children()
        .find(|child| {
            if atom {
                child.has_tag_name((ATOM, "title"))
            } else {
                unqualified(*child, "title")
            }
        })
        .map(|title| {
            let value: String = title
                .descendants()
                .filter(Node::is_text)
                .filter_map(|child| child.text())
                .collect();
            text(value, limit)
        })
        .unwrap_or_default()
}

fn media_attachment(output: &mut Discovery, node: Node<'_, '_>, label: &str) {
    if node.has_tag_name((MEDIA_RSS, "content")) {
        let kind = match node.attribute("medium") {
            Some("image") => "image",
            Some("audio") => "audio",
            Some("video") => "video",
            _ => attachment_kind(node.attribute("type").unwrap_or("")),
        };
        xml_attachment(output, node, "url", kind, label);
        for thumbnail in node
            .children()
            .filter(|child| child.has_tag_name((MEDIA_RSS, "thumbnail")))
        {
            xml_attachment(output, thumbnail, "url", "cover", "");
        }
    } else if node.has_tag_name((MEDIA_RSS, "thumbnail")) {
        xml_attachment(output, node, "url", "cover", "");
    }
}

fn xml_attachment(
    output: &mut Discovery,
    node: Node<'_, '_>,
    attribute: &str,
    kind: &str,
    label: &str,
) {
    let Some(raw) = node.attribute(attribute).map(str::trim) else {
        return;
    };
    if !valid_reference(raw) || output.truncated {
        return;
    }
    let url = Url::parse(raw).ok().or_else(|| {
        let bases: Vec<&str> = node
            .ancestors()
            .filter_map(|ancestor| ancestor.attribute((XML, "base")))
            .collect();
        let base = bases
            .into_iter()
            .rev()
            .try_fold(output.base.clone(), |base, relative| base.join(relative))
            .ok()?;
        base.join(raw).ok()
    });
    add_http(output, url, kind, label);
}

fn json(output: &mut Discovery, source: &str) -> Result<String, String> {
    let parsed: Value = serde_json::from_str(source).map_err(|_| "订阅 JSON 无效")?;
    if !matches!(
        parsed["version"].as_str(),
        Some("https://jsonfeed.org/version/1" | "https://jsonfeed.org/version/1.1")
    ) {
        return Err("无法识别订阅格式".to_owned());
    }
    let items = parsed["items"].as_array().ok_or("订阅缺少条目列表")?;
    for item in items {
        if output.truncated {
            break;
        }
        let label = item["title"].as_str().unwrap_or_default();
        let Some(attachments) = item["attachments"].as_array() else {
            continue;
        };
        for attachment in attachments {
            let raw = attachment["url"].as_str().unwrap_or("").trim();
            if valid_reference(raw) {
                add_http(
                    output,
                    output.base.join(raw).ok(),
                    attachment_kind(attachment["mime_type"].as_str().unwrap_or("")),
                    attachment["title"]
                        .as_str()
                        .filter(|title| !title.is_empty())
                        .unwrap_or(label),
                );
            }
            if output.truncated {
                break;
            }
        }
    }
    Ok(text(parsed["title"].as_str().unwrap_or_default(), 200))
}

fn valid_reference(raw: &str) -> bool {
    !raw.is_empty() && !raw.starts_with('#') && raw.len() <= 16_384
}

fn add_http(output: &mut Discovery, url: Option<Url>, kind: &str, label: &str) {
    if let Some(url) = url.filter(|url| matches!(url.scheme(), "http" | "https")) {
        output.add(url.as_str(), Some(kind), label);
    }
}

fn attachment_kind(mime: &str) -> &'static str {
    crate::resource_type::declared_kind(mime).unwrap_or("resource")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        resource_format::{self, Signature},
        static_page::MAX_RESOURCES,
    };

    fn parse(source: &str) -> Result<PageManifest, String> {
        let url = Url::parse("https://example.org/feeds/current").unwrap();
        extract(&url, source.as_bytes(), None)
    }

    #[test]
    fn atom_enclosures_and_media_rss_are_namespace_aware() {
        let source = r#"<a:feed xmlns:a="http://www.w3.org/2005/Atom"
                       xmlns:m="http://search.yahoo.com/mrss/" xml:base="../">
          <a:title>Archive</a:title>
          <a:entry xml:base="media/"><a:title>Talk</a:title>
            <a:link rel="alternate" href="page.html" />
            <a:link rel="enclosure" href="slides.pdf" type="application/pdf" />
            <link rel="enclosure" href="ignore.pdf" />
            <m:group><m:content url="clip" medium="video">
              <m:thumbnail url="thumb" />
            </m:content></m:group>
            <m:thumbnail url="https://example.org/thumb" />
            <m:content url="data:image/png;base64,AA==" />
          </a:entry>
        </a:feed>"#;
        assert!(matches!(
            resource_format::signature(source.as_bytes()),
            Some(Signature::Feed)
        ));
        let page = parse(source).unwrap();
        assert_eq!(page.title, "Archive");
        let extracted: Vec<_> = page
            .resources
            .iter()
            .map(|resource| (resource.url.as_str(), resource.kind.as_str()))
            .collect();
        assert_eq!(
            extracted,
            [
                ("https://example.org/media/slides.pdf", "file"),
                ("https://example.org/media/clip", "video"),
                ("https://example.org/media/thumb", "image"),
                ("https://example.org/thumb", "image"),
            ]
        );
    }

    #[test]
    fn json_uses_only_declared_attachments() {
        let source = r##"{"version":"https://jsonfeed.org/version/1.1","title":"Updates",
          "next_url":"https://example.org/next.json","items":[{"title":"First",
          "url":"https://example.org/article",
          "attachments":[{"url":"../asset?sig=1&v=2","mime_type":"application/octet-stream","title":"Data"},
          {"url":"https://user@example.org/other"},{"url":"#anchor"}]}]}"##;
        assert!(matches!(
            resource_format::signature(source.as_bytes()),
            Some(Signature::Feed)
        ));
        let page = parse(source).unwrap();
        assert_eq!(page.title, "Updates");
        let [resource] = page.resources.as_slice() else {
            panic!("expected one attachment");
        };
        assert_eq!(resource.url, "https://example.org/asset?sig=1&v=2");
        assert_eq!(resource.kind, "resource");
        assert_eq!(resource.name, "Data");
        assert!(parse(r#"{"metadata":{"version":"https://jsonfeed.org/version/1"}}"#).is_err());
        assert!(
            parse(r#"{"version":"https://jsonfeed.org/version/1","items":[]}"#)
                .unwrap()
                .resources
                .is_empty()
        );
    }

    #[test]
    fn feed_xml_rejects_entities_and_honors_the_attachment_limit() {
        let body = r#"<!DOCTYPE rss [<!ENTITY external SYSTEM "https://example.org/external">]>
            <rss><channel><title>&external;</title></channel></rss>"#;
        assert!(parse(body).is_err());
        let mut body = String::from("<rss><channel><item>");
        for index in 0..=MAX_RESOURCES {
            body.push_str(&format!(r#"<enclosure url="/asset/{index}"/>"#));
        }
        body.push_str("</item></channel></rss>");
        let page = parse(&body).unwrap();
        assert_eq!(page.resources.len(), MAX_RESOURCES);
        assert!(page.truncated);
    }
}
