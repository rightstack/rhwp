//! [lily] 새 표의 행 높이 · 개체 높이 회귀 (LilyOffice 에이치독스 기능 점검 2026-11-30).
//!
//! 1. 새 표(`create_table_with_options_native`)의 셀 선언 높이가 여백 합(282)뿐이고 표 개체
//!    높이가 행마다 1282 라, 행 높이를 절댓값으로 준 표의 마지막 행이 그 차이만큼 늘었다
//!    (`apply_cell_resize_updates` 가 그 차이를 "표시 여유"로 남긴다). upstream 의 표시 여유는
//!    경계 끌기(delta) 회귀 규칙(#1481)이라 그대로 두고, 절댓값 크기를 주는 포크 embed `applySizes`
//!    가 먼저 칸 높이 쓰기로 개체 높이를 행 선언 합에 맞춘다 — 그 계약을 여기서 지킨다.
//! 2. 행을 키운 뒤 다른 크기 조정을 실행 취소(스냅샷 복원)하고 그 행을 다시 줄이면 선언
//!    높이는 바뀌어도 옛 높이로 그려졌다.

use crate::document_core::DocumentCore;
use crate::model::control::Control;
use crate::model::table::Table;
use serde_json::Value;

/// 표 자리 = (문단, 컨트롤) — 테스트에서는 `para` 하나에 묶어 넘긴다.
type At = (usize, usize);

fn doc_with_table(rows: u16, cols: u16) -> (DocumentCore, At) {
    let mut core = DocumentCore::new_empty();
    core.create_blank_document_native().expect("blank document");
    let json = core.create_table_native(0, 0, 0, rows, cols).expect("table");
    let v: Value = serde_json::from_str(&json).expect("create json");
    let at = (
        v["paraIdx"].as_u64().unwrap() as usize,
        v["controlIdx"].as_u64().unwrap() as usize,
    );
    (core, at)
}

fn table(core: &DocumentCore, para: At) -> &Table {
    match &core.document().sections[0].paragraphs[para.0].controls[para.1] {
        Control::Table(t) => t.as_ref(),
        _ => panic!("not a table"),
    }
}

/// 그려진 행 높이(px) — 칸 bbox 에서 행마다(행 걸침 1 칸만).
fn laid_rows(core: &DocumentCore, para: At) -> Vec<f64> {
    let json = core
        .get_table_cell_bboxes_from_page(0, para.0, para.1, 0)
        .expect("cell bboxes");
    let cells: Vec<Value> = serde_json::from_str(&json).expect("bbox json");
    let rows = table(core, para).row_count as usize;
    let mut out = vec![0.0; rows];
    for c in &cells {
        if c["rowSpan"].as_u64() == Some(1) {
            let r = c["row"].as_u64().unwrap() as usize;
            out[r] = c["h"].as_f64().unwrap();
        }
    }
    out
}

/// 행 `row` 의 칸들을 선언 높이 `target`(HWPUNIT)으로 — 포크 embed `applySizes` 와 같은 갱신(선언 기준 delta).
fn set_row_height(core: &mut DocumentCore, para: At, row: u16, target: u32) {
    let updates: Vec<String> = table(core, para)
        .cells
        .iter()
        .enumerate()
        .filter(|(_, c)| c.row == row && c.row_span == 1)
        .map(|(i, c)| format!(r#"{{"cellIdx":{},"heightDelta":{}}}"#, i, target as i64 - c.height as i64))
        .collect();
    core.resize_table_cells_native(0, para.0, para.1, &format!("[{}]", updates.join(",")))
        .expect("resize rows");
}

fn px(hu: u32) -> f64 {
    hu as f64 * 96.0 / 7200.0
}

/// embed `dropHeightSlack` 과 같은 일 — 칸 하나의 높이를 +1 했다 되돌린다.
fn drop_height_slack(core: &mut DocumentCore, at: At) {
    let h = table(core, at).cells[0].height;
    for v in [h + 1, h] {
        core.set_cell_properties_native(0, at.0, at.1, 0, &format!(r#"{{"height":{v}}}"#))
            .expect("cell height");
    }
}

#[test]
fn height_write_resyncs_object_height_without_changing_the_drawing() {
    let (mut core, at) = doc_with_table(3, 3);
    let before = laid_rows(&core, at);
    let row_sum: u32 = table(&core, at).get_row_heights().iter().sum();
    assert!(table(&core, at).common.height > row_sum, "upstream 새 표는 표시 여유가 있다");
    drop_height_slack(&mut core, at);
    let t = table(&core, at);
    assert_eq!(t.common.height, t.get_row_heights().iter().sum::<u32>());
    assert_eq!(t.cells[0].height, 282, "칸 크기는 그대로");
    let after = laid_rows(&core, at);
    for (a, b) in before.iter().zip(&after) {
        assert!((a - b).abs() < 0.1, "그려진 행이 그대로여야 한다: {before:?} → {after:?}");
    }
}

#[test]
fn absolute_row_heights_do_not_grow_the_last_row() {
    // 여유를 둔 채(upstream): 세 행 20mm(5669HU) → 마지막 행이 3×1000HU 더 크다 — 원인 기록
    let (mut core, at) = doc_with_table(3, 3);
    for row in 0..3 {
        set_row_height(&mut core, at, row, 5669);
    }
    let rows = laid_rows(&core, at);
    assert!(rows[2] > rows[0] + 30.0, "upstream 증상 [76,76,116]: {rows:?}");

    // 여유를 먼저 없애면(embed applySizes) 세 행 모두 20mm
    let (mut core, at) = doc_with_table(3, 3);
    drop_height_slack(&mut core, at);
    for row in 0..3 {
        set_row_height(&mut core, at, row, 5669);
    }
    assert_eq!(table(&core, at).common.height, 5669 * 3);
    let rows = laid_rows(&core, at);
    for h in &rows {
        assert!((h - px(5669)).abs() < 0.6, "rows {rows:?}");
    }
}

#[test]
fn shrinking_a_row_after_undoing_another_resize_redraws_it() {
    let (mut core, para) = doc_with_table(3, 3);
    let before_grow = core.save_snapshot_native();
    drop_height_slack(&mut core, para);
    set_row_height(&mut core, para, 0, 5669); // 첫 행 20mm
    assert!((laid_rows(&core, para)[0] - px(5669)).abs() < 0.6);

    // 다른 크기 조정(열 너비) — 실행 취소 스냅샷을 남기고 바꾼 뒤 되돌린다
    let before_width = core.save_snapshot_native();
    let col0: Vec<String> = table(&core, para)
        .cells
        .iter()
        .enumerate()
        .filter(|(_, c)| c.col == 0)
        .map(|(i, _)| format!(r#"{{"cellIdx":{i},"widthDelta":-800}}"#))
        .collect();
    core.resize_table_cells_native(0, para.0, para.1, &format!("[{}]", col0.join(",")))
        .expect("resize column");
    core.restore_snapshot_native(before_width).expect("undo");
    assert!((laid_rows(&core, para)[0] - px(5669)).abs() < 0.6);

    drop_height_slack(&mut core, para);
    set_row_height(&mut core, para, 0, 4000);
    let rows = laid_rows(&core, para);
    assert!((rows[0] - px(4000)).abs() < 0.6, "첫 행이 줄어야 한다: {rows:?}");
    let _ = before_grow;
}


/// 편집 세션(불러온 HWP5 를 고친 문서 — `session_edited`) 표. 에이치독스 새 문서도 빈 HWP 를 불러 시작한다.
fn loaded_doc_with_table() -> (DocumentCore, At) {
    let (core, at) = doc_with_table(3, 3);
    let bytes = core.export_hwp_native().expect("export");
    let mut core = DocumentCore::from_bytes(&bytes).expect("reload");
    let _ = &mut core;
    (core, at)
}

#[test]
fn edit_session_shrinks_a_row_below_its_height_at_the_last_full_measure() {
    // 행 높이 하한(`floor_rows_to_prev`)은 "로드 시점 배분"인데, 스냅샷 복원(실행 취소)이 측정을
    // 지워 복원 직후 측정(첫 행 20mm)이 새 하한이 됐다 — 그 행을 줄여도 선언만 바뀌고 옛 높이로 그려졌다.
    let (mut core, at) = loaded_doc_with_table();
    drop_height_slack(&mut core, at);
    set_row_height(&mut core, at, 0, 5669);
    let s1 = core.save_snapshot_native();
    drop_height_slack(&mut core, at);
    for r in 0..3 {
        set_row_height(&mut core, at, r, 3625);
    }
    core.restore_snapshot_native(s1).expect("undo");
    assert!(core.document().layout_profile().session_edited(), "편집 세션이어야 하한이 걸린다");
    assert!((laid_rows(&core, at)[0] - px(5669)).abs() < 0.6);
    drop_height_slack(&mut core, at);
    set_row_height(&mut core, at, 0, 2835);
    let rows = laid_rows(&core, at);
    assert!((rows[0] - px(2835)).abs() < 0.6, "첫 행이 10mm 로 줄어야 한다: {rows:?}");

    // 불러온 그대로의 높은 행도(실행 취소 없이) 줄어든다 — 명시 크기는 하한보다 앞선다
    let bytes = core.export_hwp_native().expect("export");
    let mut core = DocumentCore::from_bytes(&bytes).expect("reload");
    set_row_height(&mut core, at, 1, 5669);
    let tall = core.export_hwp_native().expect("export");
    let mut core = DocumentCore::from_bytes(&tall).expect("reload tall");
    let _ = laid_rows(&core, at);
    set_row_height(&mut core, at, 1, 2835);
    let rows = laid_rows(&core, at);
    assert!((rows[1] - px(2835)).abs() < 0.6, "불러온 20mm 행이 10mm 로: {rows:?}");
}
