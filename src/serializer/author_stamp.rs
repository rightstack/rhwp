//! [lily] 저장 작성자 도장 — 문서 정보의 "작성자"·"마지막 저장한 사람".
//!
//! 호스트(LilyOffice 에이치독스)가 사용자 이름을 [`AuthorStamp`] 로 정하면 저장할 때
//! - HWPX: `Contents/content.hpf` `<opf:metadata>` 의 `creator`·`lastsaveby`
//! - HWP5: `\u{5}HwpSummaryInformation`(OLE 속성 집합)의 작성자(PID 4)·마지막 저장한 사람(PID 8)
//!
//! 에 그 이름을 쓴다. 빈 이름 = 작성자를 남기지 않는다(빈 값). 이미 있는 문서는 원래 작성자를
//! 두고 "마지막 저장한 사람"만 바꾼다(`creator == false`). 내장 템플릿으로 만든 새 문서는
//! 작성자도 그 이름이다(템플릿의 원작성자를 남기지 않는다).
//!
//! 도장이 없어도(`None`) 엔진 이름("rhwp")이나 템플릿 작성자를 작성자로 쓰지 않는다 —
//! 원본 메타데이터가 없으면 다른 형식의 원본 값(HWP5 요약 정보 ↔ HWPX metadata)을 옮기고,
//! 그것도 없으면 빈 값이다.

use crate::model::document::{AuthorStamp, Document};
use crate::model::provenance::SourceFormat;

/// `HwpSummaryInformation` 작성자 PID (`HWPPIDSI_AUTHOR`).
pub(crate) const PID_AUTHOR: u32 = 0x04;
/// `HwpSummaryInformation` 마지막 저장한 사람 PID (`HWPPIDSI_LASTAUTHOR`).
pub(crate) const PID_LAST_SAVED_BY: u32 = 0x08;

const VT_LPWSTR: u32 = 0x1F;

/// 저장에 쓸 두 칸. `None` = 원본 값을 그대로 둔다.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AuthorFields {
    /// 작성자(`creator` / PID 4)
    pub creator: Option<String>,
    /// 마지막 저장한 사람(`lastsaveby` / PID 8)
    pub last_saved_by: Option<String>,
}

fn is_summary_path(path: &str) -> bool {
    path.trim_start_matches('/') == "\u{5}HwpSummaryInformation"
        || path.trim_start_matches(['/', '\u{5}']) == "HwpSummaryInformation"
}

/// HWP5 요약 정보의 (작성자, 마지막 저장한 사람). 스트림이 없으면 둘 다 `None`.
pub(crate) fn summary_authors(
    extra_streams: &[(String, Vec<u8>)],
) -> (Option<String>, Option<String>) {
    let Some((_, data)) = extra_streams.iter().find(|(p, _)| is_summary_path(p)) else {
        return (None, None);
    };
    (
        crate::parser::hwp_summary::summary_property_string(data, PID_AUTHOR),
        crate::parser::hwp_summary::summary_property_string(data, PID_LAST_SAVED_BY),
    )
}

/// HWP5 저장 때 요약 정보에 쓸 두 칸.
///
/// HWPX 에서 온 문서의 요약 정보는 파서가 넣은 blank2010 템플릿 대체값이라(작성자가
/// 템플릿 작성자) 원본 content.hpf 값으로 바꾼다.
pub(crate) fn hwp5_fields(doc: &Document) -> AuthorFields {
    let stamp = doc.author_stamp.as_ref();
    let from_hwpx = matches!(doc.provenance.format, SourceFormat::Hwpx);
    let hpf_block = doc
        .hwpx_aux_entry("Contents/content.hpf")
        .and_then(|b| std::str::from_utf8(b).ok())
        .and_then(metadata_block);
    let hpf = |name: &str| {
        hpf_block
            .and_then(|b| meta_value(b, name))
            .unwrap_or_default()
    };
    AuthorFields {
        creator: match stamp {
            Some(AuthorStamp {
                name,
                creator: true,
            }) => Some(name.clone()),
            _ if from_hwpx => Some(hpf("creator")),
            _ => None,
        },
        last_saved_by: match stamp {
            Some(s) => Some(s.name.clone()),
            None if from_hwpx => Some(hpf("lastsaveby")),
            None => None,
        },
    }
}

/// HWP5 저장 직전 `extra_streams` 의 요약 정보에 도장을 찍는다(스트림이 없으면 그대로).
pub(crate) fn apply_hwp5(doc: &Document, extra_streams: &mut [(String, Vec<u8>)]) {
    let fields = hwp5_fields(doc);
    let mut edits: Vec<(u32, &str)> = Vec::new();
    if let Some(c) = fields.creator.as_deref() {
        edits.push((PID_AUTHOR, c));
    }
    if let Some(l) = fields.last_saved_by.as_deref() {
        edits.push((PID_LAST_SAVED_BY, l));
    }
    if edits.is_empty() {
        return;
    }
    for (path, data) in extra_streams.iter_mut() {
        if is_summary_path(path) {
            if let Some(next) = set_summary_strings(data, &edits) {
                *data = next;
            }
        }
    }
}

/// HWPX 저장 때 content.hpf metadata 에 쓸 두 칸.
///
/// `has_original_metadata` = 원본 `<opf:metadata>` 블록이 있다(그 값은 블록에 이미 있으므로
/// 도장이 있을 때만 바꾼다). 원본 블록이 없으면(HWP5 등) HWP5 요약 정보 값을 옮기고,
/// 없으면 빈 값 — 엔진 이름을 쓰지 않는다.
pub(crate) fn hwpx_fields(doc: &Document, has_original_metadata: bool) -> AuthorFields {
    let stamp = doc.author_stamp.as_ref();
    if has_original_metadata {
        return AuthorFields {
            creator: stamp.filter(|s| s.creator).map(|s| s.name.clone()),
            last_saved_by: stamp.map(|s| s.name.clone()),
        };
    }
    let (author, last) = summary_authors(&doc.extra_streams);
    AuthorFields {
        creator: Some(match stamp {
            Some(AuthorStamp {
                name,
                creator: true,
            }) => name.clone(),
            _ => author.unwrap_or_default(),
        }),
        last_saved_by: match stamp {
            Some(s) => Some(s.name.clone()),
            None => last,
        },
    }
}

// ---- content.hpf metadata ----

/// `<opf:metadata> … </opf:metadata>` 블록(태그 포함).
pub(crate) fn metadata_block(original: &str) -> Option<&str> {
    let open = original.find("<opf:metadata>")?;
    let close = original[open..].find("</opf:metadata>")? + open + "</opf:metadata>".len();
    Some(&original[open..close])
}

/// `<opf:meta name="NAME" …>`(여는 태그) 의 [시작, 끝) — 끝은 `>` 다음.
fn meta_open_tag(block: &str, name: &str) -> Option<(usize, usize)> {
    let needle = format!("<opf:meta name=\"{name}\"");
    let mut from = 0;
    while let Some(rel) = block[from..].find(&needle) {
        let start = from + rel;
        let after = &block[start + needle.len()..];
        // `name="creatorX"` 같은 다른 이름은 건너뛴다(바로 뒤가 공백·`/`·`>` 여야 한다)
        if after.starts_with([' ', '/', '>']) {
            let end = start + needle.len() + after.find('>')? + 1;
            return Some((start, end));
        }
        from = start + needle.len();
    }
    None
}

/// metadata 블록의 `opf:meta` 값(없으면 `None`, 빈 요소면 빈 문자열).
pub(crate) fn meta_value(block: &str, name: &str) -> Option<String> {
    let (_, open_end) = meta_open_tag(block, name)?;
    if block[..open_end].ends_with("/>") {
        return Some(String::new());
    }
    let close = block[open_end..].find("</opf:meta>")? + open_end;
    let raw = &block[open_end..close];
    Some(
        quick_xml::escape::unescape(raw)
            .map(|c| c.into_owned())
            .unwrap_or_else(|_| raw.to_string()),
    )
}

/// metadata 블록의 `opf:meta name=NAME` 값을 바꾼다(없으면 `</opf:metadata>` 앞에 넣는다).
pub(crate) fn set_meta_value(block: &str, name: &str, value: &str) -> String {
    let element = format!(
        "<opf:meta name=\"{name}\" content=\"text\">{}</opf:meta>",
        quick_xml::escape::escape(&crate::serializer::hwpx::utils::filter_xml_1_0_chars(value))
    );
    if let Some((start, open_end)) = meta_open_tag(block, name) {
        let end = if block[..open_end].ends_with("/>") {
            Some(open_end)
        } else {
            block[open_end..]
                .find("</opf:meta>")
                .map(|c| open_end + c + "</opf:meta>".len())
        };
        if let Some(end) = end {
            return format!("{}{}{}", &block[..start], element, &block[end..]);
        }
    }
    match block.rfind("</opf:metadata>") {
        Some(at) => format!("{}{}{}", &block[..at], element, &block[at..]),
        None => block.to_string(),
    }
}

/// 원본 metadata 블록에 도장 두 칸을 적용한다.
pub(crate) fn stamp_metadata_block(block: &str, fields: &AuthorFields) -> String {
    let mut out = block.to_string();
    if let Some(c) = &fields.creator {
        out = set_meta_value(&out, "creator", c);
    }
    if let Some(l) = &fields.last_saved_by {
        out = set_meta_value(&out, "lastsaveby", l);
    }
    out
}

// ---- HwpSummaryInformation (OLE 속성 집합) ----

fn u32_at(d: &[u8], off: usize) -> Option<u32> {
    let b: [u8; 4] = d.get(off..off.checked_add(4)?)?.try_into().ok()?;
    Some(u32::from_le_bytes(b))
}

fn lpwstr_value(s: &str) -> Vec<u8> {
    let units: Vec<u16> = s.encode_utf16().chain(std::iter::once(0)).collect();
    let mut v = Vec::with_capacity(8 + units.len() * 2 + 3);
    v.extend_from_slice(&VT_LPWSTR.to_le_bytes());
    v.extend_from_slice(&(units.len() as u32).to_le_bytes());
    for u in units {
        v.extend_from_slice(&u.to_le_bytes());
    }
    while !v.len().is_multiple_of(4) {
        v.push(0);
    }
    v
}

/// 속성 집합(구역 하나)의 문자열 속성들을 바꾸거나 더한 새 바이트. 형식을 해석하지
/// 못하면(구역이 둘 이상·손상) `None` — 호출자는 원본을 그대로 둔다.
///
/// 문자열 길이가 바뀌므로 구역을 다시 짠다: 바꾸지 않는 속성 값은 원래 바이트를 그대로
/// 옮기고(원래 오프셋 순서), 속성 오프셋 표와 구역 크기를 다시 쓴다.
pub(crate) fn set_summary_strings(data: &[u8], edits: &[(u32, &str)]) -> Option<Vec<u8>> {
    if data.len() < 48 || data[0] != 0xFE || data[1] != 0xFF {
        return None;
    }
    if u32_at(data, 24)? != 1 {
        return None;
    }
    let so = u32_at(data, 44)? as usize;
    let size = u32_at(data, so)? as usize;
    let count = u32_at(data, so + 4)? as usize;
    if count > 4096 || so.checked_add(size)? > data.len() || 8 + count * 8 > size {
        return None;
    }
    let mut entries: Vec<(u32, usize)> = Vec::with_capacity(count);
    for i in 0..count {
        let pid = u32_at(data, so + 8 + i * 8)?;
        let off = u32_at(data, so + 12 + i * 8)? as usize;
        if off < 8 + count * 8 || off > size {
            return None;
        }
        entries.push((pid, off));
    }
    // 값 길이 = 오프셋 순서로 다음 값까지(마지막은 구역 끝까지)
    let mut by_offset: Vec<usize> = (0..count).collect();
    by_offset.sort_by_key(|&i| entries[i].1);
    let mut values: Vec<(u32, Vec<u8>)> = Vec::with_capacity(count + edits.len());
    for (k, &i) in by_offset.iter().enumerate() {
        let (pid, off) = entries[i];
        let end = by_offset.get(k + 1).map(|&n| entries[n].1).unwrap_or(size);
        let value = match edits.iter().find(|(p, _)| *p == pid) {
            Some((_, s)) => lpwstr_value(s),
            None => {
                let mut v = data[so + off..so + end].to_vec();
                while !v.len().is_multiple_of(4) {
                    v.push(0);
                }
                v
            }
        };
        values.push((pid, value));
    }
    for (pid, s) in edits {
        if !entries.iter().any(|(p, _)| p == pid) {
            values.push((*pid, lpwstr_value(s)));
        }
    }
    let n = values.len();
    let header = 8 + n * 8;
    let total: usize = header + values.iter().map(|(_, v)| v.len()).sum::<usize>();
    let mut section = Vec::with_capacity(total);
    section.extend_from_slice(&(total as u32).to_le_bytes());
    section.extend_from_slice(&(n as u32).to_le_bytes());
    let mut at = header;
    for (pid, v) in &values {
        section.extend_from_slice(&pid.to_le_bytes());
        section.extend_from_slice(&(at as u32).to_le_bytes());
        at += v.len();
    }
    for (_, v) in &values {
        section.extend_from_slice(v);
    }
    let mut out = Vec::with_capacity(so + total + data.len().saturating_sub(so + size));
    out.extend_from_slice(&data[..so]);
    out.extend_from_slice(&section);
    out.extend_from_slice(&data[so + size..]);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::hwp_summary::summary_property_string;

    const TEMPLATE_SUMMARY: &[u8] =
        include_bytes!("../parser/hwpx/blank2010_assets/hwp_summary_information.bin");

    #[test]
    fn summary_strings_are_replaced_and_other_properties_survive() {
        // 템플릿 요약 정보: 작성자 · 마지막 저장한 사람 = 템플릿 작성자
        assert_ne!(
            summary_property_string(TEMPLATE_SUMMARY, PID_AUTHOR).as_deref(),
            Some("")
        );
        let date_before = summary_property_string(TEMPLATE_SUMMARY, 0x14);
        let rev_before = summary_property_string(TEMPLATE_SUMMARY, 0x09);
        assert!(date_before.is_some() && rev_before.is_some());

        let out = set_summary_strings(
            TEMPLATE_SUMMARY,
            &[(PID_AUTHOR, "홍길동"), (PID_LAST_SAVED_BY, "")],
        )
        .expect("rewrite");
        assert_eq!(
            summary_property_string(&out, PID_AUTHOR).as_deref(),
            Some("홍길동")
        );
        assert_eq!(
            summary_property_string(&out, PID_LAST_SAVED_BY).as_deref(),
            Some("")
        );
        // 다른 문자열 속성(날짜 문자열 · 개정 번호)은 그대로
        assert_eq!(summary_property_string(&out, 0x14), date_before);
        assert_eq!(summary_property_string(&out, 0x09), rev_before);
        // 다시 써도 같은 결과(멱등)
        let again =
            set_summary_strings(&out, &[(PID_AUTHOR, "홍길동"), (PID_LAST_SAVED_BY, "")]).unwrap();
        assert_eq!(again, out);
    }

    #[test]
    fn summary_rewrite_refuses_unknown_shapes() {
        assert_eq!(
            set_summary_strings(b"not a property set", &[(PID_AUTHOR, "a")]),
            None
        );
        assert_eq!(set_summary_strings(&[], &[(PID_AUTHOR, "a")]), None);
    }

    #[test]
    fn metadata_values_are_replaced_inserted_and_escaped() {
        let block = r#"<opf:metadata><opf:title/><opf:meta name="creator" content="text">손규현</opf:meta><opf:meta name="lastsaveby" content="text"/><opf:meta name="CreatedDate" content="text">2012</opf:meta></opf:metadata>"#;
        assert_eq!(meta_value(block, "creator").as_deref(), Some("손규현"));
        assert_eq!(meta_value(block, "lastsaveby").as_deref(), Some(""));
        assert_eq!(meta_value(block, "subject"), None);

        let fields = AuthorFields {
            creator: None,
            last_saved_by: Some("A&B <x>".into()),
        };
        let out = stamp_metadata_block(block, &fields);
        assert!(
            out.contains(r#"<opf:meta name="creator" content="text">손규현</opf:meta>"#),
            "{out}"
        );
        assert!(
            out.contains(
                r#"<opf:meta name="lastsaveby" content="text">A&amp;B &lt;x&gt;</opf:meta>"#
            ),
            "{out}"
        );
        assert!(
            out.contains(r#"<opf:meta name="CreatedDate" content="text">2012</opf:meta>"#),
            "{out}"
        );
        assert_eq!(meta_value(&out, "lastsaveby").as_deref(), Some("A&B <x>"));

        // 없는 칸은 끝에 더한다
        let bare = "<opf:metadata><opf:title/></opf:metadata>";
        let out = stamp_metadata_block(
            bare,
            &AuthorFields {
                creator: Some(String::new()),
                last_saved_by: Some("영일".into()),
            },
        );
        assert_eq!(
            out,
            r#"<opf:metadata><opf:title/><opf:meta name="creator" content="text"></opf:meta><opf:meta name="lastsaveby" content="text">영일</opf:meta></opf:metadata>"#
        );
    }

    // ---- 저장 끝까지(DocumentCore export → 다시 열기) ----

    use crate::document_core::DocumentCore;

    fn blank() -> DocumentCore {
        let mut core = DocumentCore::new_empty();
        core.create_blank_document_native().expect("blank");
        core
    }

    /// HWPX 저장본의 (creator, lastsaveby)
    fn hwpx_authors(bytes: &[u8]) -> (Option<String>, Option<String>) {
        let core = DocumentCore::from_bytes(bytes).expect("reopen hwpx");
        let hpf = core
            .document()
            .hwpx_aux_entry("Contents/content.hpf")
            .expect("content.hpf");
        let block = metadata_block(std::str::from_utf8(hpf).unwrap())
            .expect("metadata")
            .to_string();
        assert!(!block.contains(">rhwp<"), "engine name as author: {block}");
        (
            meta_value(&block, "creator"),
            meta_value(&block, "lastsaveby"),
        )
    }

    /// HWP5 저장본의 요약 정보 (작성자, 마지막 저장한 사람)
    fn hwp_authors(bytes: &[u8]) -> (Option<String>, Option<String>) {
        let core = DocumentCore::from_bytes(bytes).expect("reopen hwp");
        summary_authors(&core.document().extra_streams)
    }

    fn some(s: &str) -> Option<String> {
        Some(s.to_string())
    }

    #[test]
    fn new_document_without_a_name_leaves_no_author() {
        // 템플릿 작성자 · 엔진 이름 대신 빈 값(이름을 정하기 전)
        let core = blank();
        assert_eq!(
            hwp_authors(&core.export_hwp_native().unwrap()),
            (some(""), some(""))
        );
        assert_eq!(
            hwpx_authors(&core.export_hwpx_native().unwrap()),
            (some(""), some(""))
        );
        // 빈 이름(공백)을 정해도 같다
        let mut core = blank();
        core.set_save_author_native("  ", false);
        assert_eq!(
            hwp_authors(&core.export_hwp_native().unwrap()),
            (some(""), some(""))
        );
        assert_eq!(
            hwpx_authors(&core.export_hwpx_native().unwrap()),
            (some(""), some(""))
        );
    }

    #[test]
    fn new_document_takes_the_name_as_author_and_last_saver() {
        let mut core = blank();
        core.set_save_author_native(" 홍길동 ", false);
        assert_eq!(
            hwp_authors(&core.export_hwp_native().unwrap()),
            (some("홍길동"), some("홍길동"))
        );
        assert_eq!(
            hwpx_authors(&core.export_hwpx_native().unwrap()),
            (some("홍길동"), some("홍길동"))
        );
    }

    #[test]
    fn existing_document_keeps_its_author_and_stamps_the_last_saver() {
        let mut first = blank();
        first.set_save_author_native("갑", false);
        for hwpx in [false, true] {
            let bytes = if hwpx {
                first.export_hwpx_native()
            } else {
                first.export_hwp_native()
            }
            .unwrap();
            let read = |b: &[u8]| {
                if hwpx {
                    hwpx_authors(b)
                } else {
                    hwp_authors(b)
                }
            };
            // 도장 없이 다시 저장 = 원본 그대로
            let reopened = DocumentCore::from_bytes(&bytes).unwrap();
            let plain = if hwpx {
                reopened.export_hwpx_native()
            } else {
                reopened.export_hwp_native()
            }
            .unwrap();
            assert_eq!(read(&plain), (some("갑"), some("갑")), "hwpx={hwpx}");
            // 다른 사람이 저장 = 작성자는 그대로, 마지막 저장한 사람만
            let mut core = DocumentCore::from_bytes(&bytes).unwrap();
            core.set_save_author_native("을", false);
            let out = if hwpx {
                core.export_hwpx_native()
            } else {
                core.export_hwp_native()
            }
            .unwrap();
            assert_eq!(read(&out), (some("갑"), some("을")), "hwpx={hwpx}");
            // 빈 이름 = 마지막 저장한 사람을 남기지 않는다
            core.set_save_author_native("", false);
            let out = if hwpx {
                core.export_hwpx_native()
            } else {
                core.export_hwp_native()
            }
            .unwrap();
            assert_eq!(read(&out), (some("갑"), some("")), "hwpx={hwpx}");
        }
    }

    #[test]
    fn authors_carry_across_formats() {
        let mut first = blank();
        first.set_save_author_native("갑", false);
        // HWP5 → HWPX: 요약 정보 값을 metadata 로(원본 metadata 블록 없음)
        let hwp = DocumentCore::from_bytes(&first.export_hwp_native().unwrap()).unwrap();
        assert_eq!(
            hwpx_authors(&hwp.export_hwpx_native().unwrap()),
            (some("갑"), some("갑"))
        );
        // HWPX → HWP5: 파서의 템플릿 요약 정보 대신 content.hpf 값
        let hwpx = DocumentCore::from_bytes(&first.export_hwpx_native().unwrap()).unwrap();
        assert_eq!(
            hwp_authors(&hwpx.export_hwp_native().unwrap()),
            (some("갑"), some("갑"))
        );
    }

    #[test]
    fn host_made_blank_bytes_take_the_name_as_author_when_told() {
        // 호스트가 만든 빈 문서 바이트(이름 없이 저장된 새 문서)를 열어 새 문서라고 알린다
        let bytes = blank().export_hwpx_native().unwrap();
        let mut core = DocumentCore::from_bytes(&bytes).unwrap();
        core.set_save_author_native("영일", true);
        // 뒤 호출(이름 바꾸기)도 작성자 칸을 계속 맡는다
        core.set_save_author_native("영일2", false);
        assert_eq!(
            hwpx_authors(&core.export_hwpx_native().unwrap()),
            (some("영일2"), some("영일2"))
        );
        // 알리지 않으면 이미 있는 문서처럼(작성자 = 빈 값 그대로)
        let mut core = DocumentCore::from_bytes(&bytes).unwrap();
        core.set_save_author_native("영일", false);
        assert_eq!(
            hwpx_authors(&core.export_hwpx_native().unwrap()),
            (some(""), some("영일"))
        );
    }
}
