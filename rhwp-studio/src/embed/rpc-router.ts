import type { HmlSaveState } from '../core/hml-save-capability.ts';
import type { EmbedFontDecisionTraceV1 } from '../core/font-decision-trace.ts';
import { parseThemeSet, type EmbedThemeSetV1 } from './theme-ops.ts';
import {
  assertEmptyParams,
  assertOnlyParam,
  parseApplyTextCommand,
  parseBodyParagraphTarget,
  parseRevertTextCommand,
} from '../document-agent/contract.ts';
import type {
  RhwpApplyTextCommandV1,
  RhwpBodyParagraphTargetV1,
  RhwpDocumentStateV1,
  RhwpRevertTextCommandV1,
  RhwpSelectionContextV1,
  RhwpTextCommandReceiptV1,
} from '../document-agent/types.ts';
import {
  parseCharFormat,
  parseParaFormat,
  type EmbedCharFormatV1,
  type EmbedFormatStateV1,
  type EmbedStyleListV1,
  type EmbedParaFormatV1,
} from './format-bridge.ts';
import { parseMemoEdit, parseMemoInsert, type EmbedMemoEditV1, type EmbedMemoInsertV1 } from './memo-ops.ts';
import { parseFieldInsert, parseFieldSet, type EmbedFieldInsertV1, type EmbedFieldSetV1, type EmbedFieldV1 } from './field-ops.ts';
import {
  parseBandRects, parseCellAlign, parseDeleteLines, parseGridAt, parseHeaderRow, parseInsertAt, parseMove, parseSelect, parseSetBorders,
  parseCellPhases, parseCellSize, parseGridlines, parsePadding, parseResizeLine, parseResizeTable, parseSetCount, parseSetStyle, parseSplitCells, parseTextDirection,
  type EmbedSetStyleV1,
  type EmbedCellHAlignV1, type EmbedCellSizeV1, type EmbedPaddingV1, type EmbedPageRectV1, type EmbedResizeLineV1, type EmbedResizeTableV1, type EmbedSetBordersV1,
  type EmbedSetCountV1, type EmbedSplitCellsV1, type EmbedTableGridV1, type EmbedTableRefV1, type EmbedTableStateV1,
} from './table-ui-ops.ts';
import { parseCellFill, parseTableInsert, type EmbedCellFillStateV1, type EmbedCellFillV1, type EmbedTableInsertResultV1, type EmbedTableInsertV1 } from './table-ops.ts';
import { parseChartInsert, parseChartReplace, type EmbedChartInsertV1, type EmbedChartReplaceV1, type EmbedChartSelectedV1 } from './chart-ops.ts';
import {
  parsePictureImage, parsePictureInsert, parsePictureList, parsePictureRefs, parsePictureUpdate,
  type EmbedPictureInfoV1, type EmbedPictureInsertResultV1, type EmbedPictureInsertV1, type EmbedPictureListV1, type EmbedPictureRefsV1, type EmbedPictureRefV1, type EmbedPictureUpdateV1,
} from './picture-ops.ts';
import {
  parseShapeCreate, parseShapeRef, parseShapeRefs, parseShapeTyping, parseShapeUpdate,
  type EmbedShapeCreateV1, type EmbedShapeInfoV1, type EmbedShapeRefV1, type EmbedShapeRefsV1, type EmbedShapeUpdateV1,
} from './shape-ops.ts';
import { parsePageFill, parseShapeInsert, type EmbedPageFillV1, type EmbedPageOpResultV1, type EmbedShapeInsertV1 } from './page-ops.ts';
import { parseTextInsert, type EmbedTextInsertResultV1, type EmbedTextInsertV1 } from './text-ops.ts';
import { parseMarkdownRules } from './markdown-rules.ts';
import {
  parseCodePaint, parseInsertBlocks, sanitizeLanguage, type CodeBlockInfoV1, type CodePaintV1, type InsertBlockV1,
} from './code-blocks.ts';
import type {
  CanvasKitRenderModeRequest,
  CanvasKitSurfaceRequest,
  LayerRenderProfile,
  RenderBackend,
  RenderBackendRequest,
} from '../view/render-backend.ts';

export interface EmbedNotifySavedResult {
  ok: true;
  wasDirty: boolean;
}

export interface EmbedRpcHandlers {
  ready(): Promise<boolean>;
  loadFile(
    data: Uint8Array,
    fileName: string,
    skipUnsavedGuard: boolean,
    suppressDialogs: boolean,
    /** [lily] 열기 암호(document-password-v1). 없고 suppressDialogs 면 암호 문서는 PASSWORD_REQUIRED 로 거절 */
    password?: string,
  ): Promise<{ pageCount: number }>;
  pageCount(): Promise<number>;
  getRendererDiagnostics(page: number): Promise<EmbedRendererDiagnosticsV1>;
  getFontDecisionTrace(page: number, maxCharacters: number): Promise<EmbedFontDecisionTraceV1>;
  getPageSvg(page: number, profile?: 'screen' | 'print'): Promise<string>;
  /** [lily] password 가 있으면 암호 문서로(HWP5 EncryptVersion 4 · ODF AES-256-CBC HWPX) */
  exportHwp(password?: string): Promise<Uint8Array>;
  exportHwpx(password?: string): Promise<Uint8Array>;
  exportHml(): Promise<Uint8Array>;
  getHmlSaveState(): Promise<HmlSaveState>;
  exportHwpVerify(): Promise<unknown>;
  notifySaved(fileName?: string): Promise<EmbedNotifySavedResult>;
  getDocumentState(): Promise<RhwpDocumentStateV1>;
  getSelectionContext(): Promise<RhwpSelectionContextV1>;
  applyTextCommand(command: RhwpApplyTextCommandV1): Promise<RhwpTextCommandReceiptV1>;
  revertTextCommand(command: RhwpRevertTextCommandV1): Promise<RhwpTextCommandReceiptV1>;
  focusTarget(target: RhwpBodyParagraphTargetV1): Promise<{ focused: boolean; page: number }>;

  // ── 브리지 확장 (P4) ────────────────────────────────────
  // 자동화·플러그인·창 제어. 부모는 **구조화 복제 가능한 값만** 보낼 수 있으므로 함수를 받는
  // 표면(예: 확장 커맨드 등록)은 여기 없다 — 그건 iframe 안의 플러그인만 할 수 있다.
  automationList(): Promise<unknown>;
  automationMenuModel(): Promise<unknown>;
  automationIsEnabled(id: string): Promise<boolean>;
  automationExecute(
    id: string,
    params?: Record<string, unknown>,
    options?: { allowDialog?: boolean },
  ): Promise<unknown>;
  automationContext(): Promise<unknown>;
  pluginList(): Promise<unknown>;
  pluginLoad(id: string): Promise<unknown>;
  pluginUnload(id: string): Promise<unknown>;
  pluginInvoke(id: string, method: string, args: unknown[]): Promise<unknown>;
  chromeGet(): Promise<unknown>;
  chromeSet(next: Record<string, unknown>): Promise<unknown>;

  // ── 글꼴 (호스트 글꼴 선택기) ────────────────────────────
  // 문서 글꼴은 DocInfo 글꼴 표(getDocumentInfo().fontsUsed)에서 읽는다 — 본문 run 을 훑지 않는다.
  fontsDocument(): Promise<EmbedDocumentFontsV1>;
  fontsStatus(names: string[]): Promise<EmbedFontStatusV1[]>;
  fontsActivate(name: string): Promise<EmbedFontActivationV1>;
  fontsCurrent(): Promise<{ fontName: string | null }>;
  fontsApply(name: string): Promise<{ ok: boolean; activation: EmbedFontActivationV1 }>;

  // ── [lily] 서식 값 (호스트 서식 패널·단추 눌림) ─────────────
  /** 캐럿 위치의 글자·문단 모양 값(pt·%) */
  formatGet(): Promise<EmbedFormatStateV1>;
  /** 선택 영역(없으면 캐럿 대기 서식)에 글자 모양 — studio 서식 줄과 같은 길 */
  formatSetChar(props: EmbedCharFormatV1): Promise<{ ok: boolean }>;
  /** 캐럿·선택 문단에 문단 모양 — studio 정렬 단추와 같은 길(실행 취소 기록) */
  formatSetPara(props: EmbedParaFormatV1): Promise<{ ok: boolean }>;
  /** [lily] 문단 스타일 목록 + 캐럿 문단 스타일(호스트 리본 스타일 칸·갤러리) */
  styleList(): Promise<EmbedStyleListV1>;

  // ── [lily] 상태 표시줄 단·줄·칸 ─────────────────────────────
  /** 캐럿의 단·줄(쪽 안)·칸. 본문 문단이 아니면(표·머리말·각주 안) null */
  statusCaret(): Promise<EmbedCaretPositionV1 | null>;

  // ── [lily] 본문 문단 안 글자 범위 고르기(호스트 찾기 결과) ─────
  selectRange(range: EmbedBodyRangeV1): Promise<{ selected: boolean }>;

  // ── [lily] 메모 넣기·고치기(호스트 메모 패널) ─────────────────
  /** 캐럿(선택이 있으면 그 시작)에 메모. 본문 문단이 아니면 ok: false */
  memoInsert(req: EmbedMemoInsertV1): Promise<{ ok: boolean; memoIndex?: number }>;
  /** 메모 번호로 글 바꾸기 */
  memoEdit(req: EmbedMemoEditV1): Promise<{ ok: boolean }>;

  // ── [lily] 누름틀 넣기 · 목록 · 값 넣기(호스트 채울 자리 · 명령 검색 · 템플릿) ──
  /** 캐럿(선택이 있으면 그 시작)에 빈 누름틀 — 본문 · 표 칸 · 글상자. 실행 취소 한 단계 */
  fieldInsert(req: EmbedFieldInsertV1): Promise<{ ok: boolean; fieldId?: number }>;
  /** 문서의 누름틀(문서 차례) */
  fieldList(): Promise<EmbedFieldV1[]>;
  /** 누름틀 하나에 값(fieldId 또는 이름 + occurrence). 실행 취소 한 단계 */
  fieldSet(req: EmbedFieldSetV1): Promise<{ ok: boolean; fieldId?: number }>;

  // ── [lily] 캐럿 자리에 표 만들기 + 칸의 글(실행 취소 한 단계) ──
  tableInsert(req: EmbedTableInsertV1): Promise<EmbedTableInsertResultV1>;
  /** [lily] 쪽 바탕색 · 꾸밈 도형 */
  pageSetFill(req: EmbedPageFillV1): Promise<EmbedPageOpResultV1>;
  /** [lily] 캐럿 칸 바탕색 읽기 · 셀 블록(없으면 캐럿 칸) 바탕색 바꾸기(실행 취소 한 단계) */
  tableCellFill(): Promise<EmbedCellFillStateV1>;
  tableSetCellFill(req: EmbedCellFillV1): Promise<{ ok: boolean }>;
  /** [lily] 호스트 표 덧그림·도구 줄(table-ui-ops.ts): 쪽 점 아래 표 꼴 · 표 상태 · 줄 사각형 · 셀 블록 고르기 · 경계에 넣기 · 지우기 · 옮기기 · 테두리 · 세로 맞춤 · 제목 줄 */
  tableGridAt(req: { page: number; fx: number; fy: number }): Promise<EmbedTableGridV1 | null>;
  tableState(): Promise<EmbedTableStateV1 | null>;
  tableBandRects(req: EmbedTableRefV1 & { axis: 'row' | 'col'; from: number; to: number }): Promise<EmbedPageRectV1[]>;
  tableSelect(req: EmbedTableRefV1 & { r0: number; c0: number; r1: number; c1: number }): Promise<{ ok: boolean }>;
  tableInsertAt(req: EmbedTableRefV1 & { axis: 'row' | 'col'; line: number }): Promise<{ ok: boolean; index?: number; rects?: EmbedPageRectV1[] }>;
  tableDeleteLines(req: { what: 'rows' | 'cols' | 'table' }): Promise<{ ok: boolean }>;
  tableMove(req: EmbedTableRefV1 & { axis: 'row' | 'col'; from: number; line: number }): Promise<{ ok: boolean; index?: number; rects?: EmbedPageRectV1[]; reason?: string }>;
  tableSetBorders(req: EmbedSetBordersV1): Promise<{ ok: boolean }>;
  tableSetCellAlign(req: { v?: 'top' | 'center' | 'bottom'; h?: EmbedCellHAlignV1 }): Promise<{ ok: boolean }>;
  tableSetHeaderRow(req: { on: boolean }): Promise<{ ok: boolean }>;
  /** [lily 2] 열 수 · 행 수 · 경계 끌기 · 표 크기 · 투명 선 · 셀 크기 · 표 안 여백 · 글 방향 · 셀 나누기 · 원래대로 */
  tableSetCount(req: EmbedSetCountV1): Promise<{ ok: boolean; rects?: EmbedPageRectV1[] }>;
  tableResizeLine(req: EmbedResizeLineV1): Promise<{ ok: boolean }>;
  tableResize(req: EmbedResizeTableV1): Promise<{ ok: boolean }>;
  tableSetGridlines(req: { on: boolean }): Promise<{ ok: boolean }>;
  tableSetCellSize(req: EmbedCellSizeV1): Promise<{ ok: boolean }>;
  tableSetPadding(req: EmbedPaddingV1): Promise<{ ok: boolean }>;
  tableSetTextDirection(req: { dir: 'horizontal' | 'vertical' }): Promise<{ ok: boolean }>;
  tableSplitCells(req: EmbedSplitCellsV1): Promise<{ ok: boolean }>;
  tableResetStyle(): Promise<{ ok: boolean }>;
  /** [lily 3] 표 스타일 · 스타일 옵션(칸마다 직접 꾸밈 + 설명문 표지) */
  tableSetStyle(req: EmbedSetStyleV1): Promise<{ ok: boolean }>;
  /** [lily 3] F5 셀 선택 단계(점 · 상태 글 · F5 반복 · 단계별 방향키) 켜고 끄기 */
  tableSetCellPhases(req: { on: boolean }): Promise<{ ok: boolean }>;
  shapeInsert(req: EmbedShapeInsertV1): Promise<EmbedPageOpResultV1>;
  /** [lily] 차트(그림 + 설명에 실은 정의) 넣기 · 고른 차트 읽기 · 바꾸기 */
  pictureInsert(req: EmbedPictureInsertV1): Promise<EmbedPictureInsertResultV1>;
  /** [lily] 떠 있는 그림 목록 · 고른 그림 · 고르기 · 고치기 · 지우기 · 원본 바이트 */
  pictureList(req: { descriptionPrefix?: string }): Promise<EmbedPictureListV1>;
  pictureSelected(): Promise<{ items: EmbedPictureInfoV1[] }>;
  pictureSelect(req: EmbedPictureRefsV1): Promise<{ ok: boolean }>;
  pictureUpdate(req: EmbedPictureUpdateV1): Promise<{ ok: boolean }>;
  pictureDelete(req: EmbedPictureRefsV1): Promise<{ ok: boolean }>;
  pictureImage(req: EmbedPictureRefV1): Promise<{ data: string } | null>;
  /** [lily] 문서 테마(색 메뉴 테마 고르기): 이름 읽기 · 바꾸기(테마 책갈피 + 박힌 색 옮기기, 한 단계) */
  themeGet(): Promise<{ name: string | null }>;
  themeSet(req: EmbedThemeSetV1): Promise<{ ok: boolean; remapped?: number }>;
  /** [lily] 본문 도형: 넣기 · 목록 · 고른 것 · 고르기 · 고치기 · 지우기 · 도형 글 · 묶기 · 풀기 · 고른 채 치기 */
  shapeCreate(req: EmbedShapeCreateV1): Promise<{ ok: boolean; ref?: EmbedShapeRefV1 }>;
  shapeList(): Promise<{ pages: { widthMm: number; heightMm: number }[]; items: EmbedShapeInfoV1[] }>;
  shapeSelected(): Promise<{ items: EmbedShapeInfoV1[] }>;
  shapeSelect(req: EmbedShapeRefsV1): Promise<{ ok: boolean }>;
  shapeUpdate(req: EmbedShapeUpdateV1): Promise<{ ok: boolean }>;
  shapeDelete(req: EmbedShapeRefsV1): Promise<{ ok: boolean }>;
  shapeEditText(req: EmbedShapeRefV1): Promise<{ ok: boolean }>;
  shapeGroup(req: EmbedShapeRefsV1): Promise<{ ok: boolean; ref?: EmbedShapeRefV1 }>;
  shapeUngroup(req: EmbedShapeRefV1): Promise<{ ok: boolean }>;
  shapeSetTyping(req: { on: boolean }): Promise<{ ok: boolean }>;
  shapeImage(req: EmbedShapeRefV1): Promise<{ data: string } | null>;
  chartInsert(req: EmbedChartInsertV1): Promise<EmbedPageOpResultV1>;
  chartSelected(): Promise<EmbedChartSelectedV1 | null>;
  chartReplace(req: EmbedChartReplaceV1): Promise<EmbedPageOpResultV1>;

  // ── [lily] 본문 위치에 글 넣기(줄바꿈 = 문단 나누기, 실행 취소 한 단계) ──
  textInsert(req: EmbedTextInsertV1): Promise<EmbedTextInsertResultV1>;

  // ── [lily] 마크다운 입력 규칙·코드 블록(호스트가 켤 때만 — 기본 꺼짐) ──
  /** 입력 규칙 켬/끔(`# `~`### `·`**굵게**`·```언어 + Enter) */
  markdownSetRules(req: { enabled: boolean }): Promise<{ ok: boolean }>;
  /** 캐럿(선택이 있으면 바꿈)에 블록 = 문단 하나씩, 스타일·굵게·코드 언어까지 실행 취소 한 단계 */
  textInsertBlocks(req: { blocks: InsertBlockV1[] }): Promise<{ ok: boolean; section?: number; paragraph?: number; offset?: number; reason?: string }>;
  /** 문서의 코드 블록(본문) */
  codeBlocks(): Promise<CodeBlockInfoV1[]>;
  /** 캐럿이 있는 코드 블록(없으면 null) */
  codeContext(): Promise<{ section: number; paragraph: number; count: number; lang: string } | null>;
  /** 블록 언어 바꾸기(실행 취소 한 단계) */
  codeSetLanguage(req: { section: number; paragraph: number; lang: string }): Promise<{ ok: boolean }>;
  /** 문법 강조 칠하기 — 실행 취소 기록·dirty 없음 */
  codePaint(req: CodePaintV1): Promise<{ painted: number }>;

  // ── [lily] 문서 암호(document-password-v1) — 암호 문자열은 studio 가 보관하지 않는다 ──
  /** 저장에 암호가 필요한 문서인가(암호로 열었거나 호스트가 켰다) */
  securityGet(): Promise<EmbedSecurityStateV1>;
  /** 저장 암호 필요 표시를 켜고 끈다. 켜면 studio 자동 복구 draft(평문)를 지우고 더 쓰지 않는다 */
  securitySet(req: EmbedSecurityStateV1): Promise<EmbedSecurityStateV1>;

  // ── [lily] 저장 작성자(document-author-v1) — 편집이 아니다(실행 취소 · dirty 없음) ──
  /** 호스트가 정한 저장 작성자(null = 정하지 않음 — 엔진 기본) */
  authorGet(): Promise<EmbedAuthorStateV1>;
  /**
   * 저장 작성자를 정한다. 빈 이름 = 작성자를 남기지 않는다. 이미 있는 문서는 마지막 저장한 사람만 바뀐다.
   * creator = 지금 문서는 호스트가 만든 새 문서(작성자 칸도 이 이름)
   */
  authorSet(req: { name: string; creator: boolean }): Promise<EmbedAuthorStateV1>;
}

/** [lily] 저장 작성자 상태 */
export interface EmbedAuthorStateV1 {
  name: string | null;
}

/** [lily] 문서 암호 상태 */
export interface EmbedSecurityStateV1 {
  requiresPasswordForSave: boolean;
}

/** [lily] 열기 암호 오류 — 호스트가 code 로 가른다(runtime 이 응답 error.code 로 싣는다) */
export type EmbedPasswordErrorCode = 'PASSWORD_REQUIRED' | 'PASSWORD_REJECTED';
export class EmbedPasswordError extends Error {
  readonly embedCode: EmbedPasswordErrorCode;
  constructor(code: EmbedPasswordErrorCode, message: string) {
    super(message);
    this.name = 'EmbedPasswordError';
    this.embedCode = code;
  }
}

/** [lily] 암호 인자: 없으면 undefined, 있으면 1–255 자 문자열(한컴 · upstream 저장 대화 상자 한도) */
function asPassword(value: unknown): string | undefined {
  if (value === undefined) return undefined;
  if (typeof value !== 'string' || value.length === 0 || value.length > 255) {
    throw new Error('password must be a string of 1..255 characters');
  }
  return value;
}

/** 본문 문단 안 [start, end) 글자(문단 오프셋) */
export interface EmbedBodyRangeV1 {
  section: number;
  paragraph: number;
  start: number;
  end: number;
}

function parseBodyRange(value: unknown): EmbedBodyRangeV1 {
  const r = asParams(value);
  assertOnlyKeys(r, ['section', 'paragraph', 'start', 'end'], 'range');
  for (const key of ['section', 'paragraph', 'start', 'end'] as const) {
    if (!Number.isSafeInteger(r[key]) || (r[key] as number) < 0) throw new Error(`range.${key} must be a non-negative safe integer`);
  }
  if ((r.end as number) < (r.start as number)) throw new Error('range.end must not be before range.start');
  return r as unknown as EmbedBodyRangeV1;
}

/** 단·줄·칸(모두 1부터). page = 전체 쪽 번호(0부터, 쪽 배치에서 못 찾으면 -1) */
export interface EmbedCaretPositionV1 {
  page: number;
  column: number;
  line: number;
  char: number;
}

export type EmbedWebFontSupplyV1 = 'loaded' | 'registered' | 'catalogued' | 'absent';

export interface EmbedDocumentFontV1 {
  fontName: string;
  /** studio 판단: available | needs-local-check | web-substitute | missing */
  status: string;
  source: string;
  /** 지금 화면에 대신 쓰는 글꼴(없으면 null) */
  substituteFont: string | null;
  webSupply: EmbedWebFontSupplyV1;
  /** 이 이름에 등록된 웹 글꼴 파일(예: 'fonts/NotoSerifKR-Regular.woff2'). 상용 글꼴 이름에 오픈 글꼴 파일을
   *  대역으로 붙인 항목이 있으므로 호스트는 파일의 실제 글꼴과 이름을 비교해 "대체 중"을 가린다 */
  webSupplyFile: string | null;
}

export interface EmbedDocumentFontsV1 {
  fonts: EmbedDocumentFontV1[];
  /** 엔진 기본 대체 글꼴 */
  fallbackFont: string | null;
  localSupported: boolean;
  localSnapshotStored: boolean;
}

export interface EmbedFontStatusV1 {
  name: string;
  webSupply: EmbedWebFontSupplyV1;
  /** true = OS 설치 확인, false = 확인 안 됨(없다는 뜻이 아님) */
  local: boolean;
  webSupplyFile: string | null;
}

export interface EmbedFontActivationV1 {
  ok: boolean;
  /** loaded: 웹 글꼴 적재 확인 · local: OS 글꼴로 이미 사용 가능 · not-supplied: 공급 경로 없음 · failed: 적재 실패 */
  result: 'loaded' | 'local' | 'not-supplied' | 'failed';
  webSupply: EmbedWebFontSupplyV1;
}

function asFontName(value: unknown): string {
  if (typeof value !== 'string' || value.trim().length === 0 || value.length > 256) {
    throw new Error('name must be a non-empty string (max 256)');
  }
  return value.trim();
}

function asFontNames(value: unknown): string[] {
  if (!Array.isArray(value) || value.length > 512) {
    throw new Error('names must be an array of at most 512 font names');
  }
  return value.map(asFontName);
}

export interface EmbedRendererDiagnosticsV1 {
  schemaVersion: 1;
  request: EmbedRendererRuntimeRequestV1 | null;
  initialized: boolean;
  initializationError: string | null;
  effectiveBackend: 'canvas2d' | 'canvaskit' | null;
  backendFallbackReason: string | null;
  selection: unknown;
  page: { index: number; canvaskit: unknown };
}

export interface EmbedRendererRuntimeRequestV1 {
  backend: Omit<RenderBackendRequest, 'backend'> & { backend: RenderBackend };
  canvaskitMode: CanvasKitRenderModeRequest;
  canvaskitSurface: CanvasKitSurfaceRequest;
  renderProfile: LayerRenderProfile;
}

function asParams(value: unknown): Record<string, unknown> {
  return typeof value === 'object' && value !== null ? value as Record<string, unknown> : {};
}

function assertOnlyKeys(value: Record<string, unknown>, allowed: readonly string[], label: string): void {
  const unknown = Object.keys(value).filter(key => !allowed.includes(key));
  if (unknown.length > 0) throw new Error(`${label} contains unknown field: ${unknown.sort()[0]}`);
}

/** 비어 있지 않은 문자열 식별자. 라우터에서 거르지 않으면 핸들러마다 같은 검사를 반복한다. */
function asId(value: unknown): string {
  if (typeof value !== 'string' || value.length === 0) {
    throw new Error('id must be a non-empty string');
  }
  return value;
}

function asBytes(value: unknown, allowLegacyArray: boolean): Uint8Array {
  if (value instanceof Uint8Array) return value;
  if (value instanceof ArrayBuffer) return new Uint8Array(value);
  if (allowLegacyArray && Array.isArray(value)) return new Uint8Array(value);
  throw new Error('loadFile requires binary data');
}

export async function routeEmbedRequest(
  method: string,
  rawParams: unknown,
  handlers: EmbedRpcHandlers,
  allowLegacyArray = false,
): Promise<unknown> {
  const params = asParams(rawParams);
  switch (method) {
    case 'ready': return handlers.ready();
    case 'loadFile':
      return handlers.loadFile(
        asBytes(params.data, allowLegacyArray),
        typeof params.fileName === 'string' ? params.fileName : 'document.hwp',
        params.skipUnsavedGuard === true,
        params.suppressDialogs === true,
        asPassword(params.password),
      );
    case 'pageCount': return handlers.pageCount();
    case 'getRendererDiagnostics': {
      const page = params.page ?? 0;
      if (!Number.isSafeInteger(page) || (page as number) < 0) {
        throw new Error('page must be a non-negative safe integer');
      }
      return handlers.getRendererDiagnostics(page as number);
    }
    case 'getFontDecisionTrace': {
      assertOnlyKeys(params, ['page', 'limits'], 'getFontDecisionTrace params');
      const page = params.page ?? 0;
      if (!Number.isSafeInteger(page) || (page as number) < 0) {
        throw new Error('page must be a non-negative safe integer');
      }
      const limits = params.limits === undefined ? {} : asParams(params.limits);
      if (params.limits !== undefined
        && (typeof params.limits !== 'object' || params.limits === null || Array.isArray(params.limits))) {
        throw new Error('limits must be an object');
      }
      assertOnlyKeys(limits, ['maxCharacters'], 'getFontDecisionTrace limits');
      const maxCharacters = limits.maxCharacters ?? 1024;
      if (!Number.isSafeInteger(maxCharacters)
        || (maxCharacters as number) < 1 || (maxCharacters as number) > 4096) {
        throw new Error('maxCharacters must be a safe integer in 1..=4096');
      }
      return handlers.getFontDecisionTrace(page as number, maxCharacters as number);
    }
    case 'getPageSvg': {
      // [lily] profile 'print' = 조판 부호 등 화면 전용 표시 없이(인자 없으면 예전과 같음)
      if (params.profile !== undefined && params.profile !== 'screen' && params.profile !== 'print') {
        throw new Error("profile must be 'screen' or 'print'");
      }
      return handlers.getPageSvg(typeof params.page === 'number' ? params.page : 0, params.profile);
    }
    case 'exportHwp': return handlers.exportHwp(asPassword(params.password));
    case 'exportHwpx': return handlers.exportHwpx(asPassword(params.password));
    case 'exportHml': return handlers.exportHml();
    case 'getHmlSaveState': return handlers.getHmlSaveState();
    case 'exportHwpVerify': return handlers.exportHwpVerify();
    case 'notifySaved': return handlers.notifySaved(
      typeof params.fileName === 'string' && params.fileName.length > 0
        ? params.fileName
        : undefined,
    );
    case 'getDocumentState':
      assertEmptyParams(params, 'getDocumentState params');
      return handlers.getDocumentState();
    case 'getSelectionContext':
      assertEmptyParams(params, 'getSelectionContext params');
      return handlers.getSelectionContext();
    case 'applyTextCommand': return handlers.applyTextCommand(parseApplyTextCommand(
      assertOnlyParam(params, 'command', 'applyTextCommand params'),
    ));
    case 'revertTextCommand': return handlers.revertTextCommand(parseRevertTextCommand(
      assertOnlyParam(params, 'command', 'revertTextCommand params'),
    ));
    case 'focusTarget': return handlers.focusTarget(parseBodyParagraphTarget(
      assertOnlyParam(params, 'target', 'focusTarget params'),
    ));
    // ── 브리지 확장 (P4) ──────────────────────────────────
    case 'automation.list': return handlers.automationList();
    case 'automation.menuModel': return handlers.automationMenuModel();
    case 'automation.isEnabled': return handlers.automationIsEnabled(asId(params.id));
    case 'automation.execute': return handlers.automationExecute(
      asId(params.id),
      typeof params.params === 'object' && params.params !== null
        ? params.params as Record<string, unknown>
        : undefined,
      { allowDialog: params.allowDialog === true },
    );
    case 'automation.context': return handlers.automationContext();
    case 'plugin.list': return handlers.pluginList();
    case 'plugin.load': return handlers.pluginLoad(asId(params.id));
    case 'plugin.unload': return handlers.pluginUnload(asId(params.id));
    case 'plugin.invoke': return handlers.pluginInvoke(
      asId(params.id), asId(params.method), Array.isArray(params.args) ? params.args : [],
    );
    case 'chrome.get': return handlers.chromeGet();
    case 'chrome.set': return handlers.chromeSet(asParams(params.visibility));
    case 'fonts.document': return handlers.fontsDocument();
    case 'fonts.status': return handlers.fontsStatus(asFontNames(params.names));
    case 'fonts.activate': return handlers.fontsActivate(asFontName(params.name));
    case 'fonts.current': return handlers.fontsCurrent();
    case 'fonts.apply': return handlers.fontsApply(asFontName(params.name));
    case 'format.get': return handlers.formatGet();
    case 'format.setChar': return handlers.formatSetChar(parseCharFormat(params.props));
    case 'format.setPara': return handlers.formatSetPara(parseParaFormat(params.props));
    case 'style.list': return handlers.styleList();
    case 'status.caret': return handlers.statusCaret();
    case 'select.range': return handlers.selectRange(parseBodyRange(params.range));
    case 'memo.insert':
      assertOnlyKeys(params, ['text', 'author'], 'memo.insert params');
      return handlers.memoInsert(parseMemoInsert(params));
    case 'memo.edit':
      assertOnlyKeys(params, ['memoIndex', 'text'], 'memo.edit params');
      return handlers.memoEdit(parseMemoEdit(params));
    case 'field.insert':
      assertOnlyKeys(params, ['name', 'guide', 'memo', 'editable'], 'field.insert params');
      return handlers.fieldInsert(parseFieldInsert(params));
    case 'field.list':
      assertEmptyParams(params, 'field.list params');
      return handlers.fieldList();
    case 'field.set':
      assertOnlyKeys(params, ['fieldId', 'name', 'occurrence', 'value'], 'field.set params');
      return handlers.fieldSet(parseFieldSet(params));
    case 'table.insert':
      assertOnlyKeys(params, ['rows', 'cols', 'cells', 'widthsMm', 'heightsMm', 'format', 'cellPaddingMm', 'headerRow', 'style'], 'table.insert params');
      return handlers.tableInsert(parseTableInsert(params));
    case 'table.cellFill':
      assertOnlyKeys(params, [], 'table.cellFill params');
      return handlers.tableCellFill();
    case 'table.setCellFill':
      assertOnlyKeys(params, ['color'], 'table.setCellFill params');
      return handlers.tableSetCellFill(parseCellFill(params));
    case 'table.gridAt':
      assertOnlyKeys(params, ['page', 'fx', 'fy'], 'table.gridAt params');
      return handlers.tableGridAt(parseGridAt(params));
    case 'table.state':
      assertOnlyKeys(params, [], 'table.state params');
      return handlers.tableState();
    case 'table.bandRects':
      assertOnlyKeys(params, ['sec', 'ppi', 'ci', 'axis', 'from', 'to'], 'table.bandRects params');
      return handlers.tableBandRects(parseBandRects(params));
    case 'table.select':
      assertOnlyKeys(params, ['sec', 'ppi', 'ci', 'r0', 'c0', 'r1', 'c1'], 'table.select params');
      return handlers.tableSelect(parseSelect(params));
    case 'table.insertAt':
      assertOnlyKeys(params, ['sec', 'ppi', 'ci', 'axis', 'line'], 'table.insertAt params');
      return handlers.tableInsertAt(parseInsertAt(params));
    case 'table.deleteLines':
      assertOnlyKeys(params, ['what'], 'table.deleteLines params');
      return handlers.tableDeleteLines(parseDeleteLines(params));
    case 'table.move':
      assertOnlyKeys(params, ['sec', 'ppi', 'ci', 'axis', 'from', 'line'], 'table.move params');
      return handlers.tableMove(parseMove(params));
    case 'table.setBorders':
      assertOnlyKeys(params, ['kind', 'on', 'style', 'widthPt', 'color'], 'table.setBorders params');
      return handlers.tableSetBorders(parseSetBorders(params));
    case 'table.setCellAlign':
      assertOnlyKeys(params, ['v', 'h'], 'table.setCellAlign params');
      return handlers.tableSetCellAlign(parseCellAlign(params));
    case 'table.setHeaderRow':
      assertOnlyKeys(params, ['on'], 'table.setHeaderRow params');
      return handlers.tableSetHeaderRow(parseHeaderRow(params));
    case 'table.setCount':
      assertOnlyKeys(params, ['sec', 'ppi', 'ci', 'axis', 'n'], 'table.setCount params');
      return handlers.tableSetCount(parseSetCount(params));
    case 'table.resizeLine':
      assertOnlyKeys(params, ['sec', 'ppi', 'ci', 'axis', 'line', 'deltaPx', 'mode'], 'table.resizeLine params');
      return handlers.tableResizeLine(parseResizeLine(params));
    case 'table.resize':
      assertOnlyKeys(params, ['sec', 'ppi', 'ci', 'page', 'widthPx', 'heightPx'], 'table.resize params');
      return handlers.tableResize(parseResizeTable(params));
    case 'table.setGridlines':
      assertOnlyKeys(params, ['on'], 'table.setGridlines params');
      return handlers.tableSetGridlines(parseGridlines(params));
    case 'table.setCellSize':
      assertOnlyKeys(params, ['rowHeightMm', 'colWidthMm'], 'table.setCellSize params');
      return handlers.tableSetCellSize(parseCellSize(params));
    case 'table.setPadding':
      assertOnlyKeys(params, ['top', 'bottom', 'left', 'right'], 'table.setPadding params');
      return handlers.tableSetPadding(parsePadding(params));
    case 'table.setTextDirection':
      assertOnlyKeys(params, ['dir'], 'table.setTextDirection params');
      return handlers.tableSetTextDirection(parseTextDirection(params));
    case 'table.splitCells':
      assertOnlyKeys(params, ['rows', 'cols', 'mergeFirst'], 'table.splitCells params');
      return handlers.tableSplitCells(parseSplitCells(params));
    case 'table.resetStyle':
      assertOnlyKeys(params, [], 'table.resetStyle params');
      return handlers.tableResetStyle();
    case 'table.setStyle':
      assertOnlyKeys(params, ['style', 'clearText'], 'table.setStyle params');
      return handlers.tableSetStyle(parseSetStyle(params));
    case 'table.setCellPhases':
      assertOnlyKeys(params, ['on'], 'table.setCellPhases params');
      return handlers.tableSetCellPhases(parseCellPhases(params));
    case 'page.setFill':
      assertOnlyKeys(params, ['color'], 'page.setFill params');
      return handlers.pageSetFill(parsePageFill(params));
    case 'shape.insert':
      assertOnlyKeys(params, ['kind', 'xMm', 'yMm', 'widthMm', 'heightMm', 'fill', 'transparency'], 'shape.insert params');
      return handlers.shapeInsert(parseShapeInsert(params));
    case 'picture.insert':
      assertOnlyKeys(params, ['png', 'widthMm', 'heightMm', 'xMm', 'yMm', 'rotationDeg', 'description', 'page'], 'picture.insert params');
      return handlers.pictureInsert(parsePictureInsert(params));
    case 'picture.list':
      assertOnlyKeys(params, ['descriptionPrefix'], 'picture.list params');
      return handlers.pictureList(parsePictureList(params));
    case 'picture.selected': return handlers.pictureSelected();
    case 'picture.select':
      assertOnlyKeys(params, ['items'], 'picture.select params');
      return handlers.pictureSelect(parsePictureRefs(params));
    case 'picture.update':
      assertOnlyKeys(params, ['items', 'select'], 'picture.update params');
      return handlers.pictureUpdate(parsePictureUpdate(params));
    case 'picture.delete':
      assertOnlyKeys(params, ['items'], 'picture.delete params');
      return handlers.pictureDelete(parsePictureRefs(params));
    case 'picture.image':
      assertOnlyKeys(params, ['sec', 'para', 'ci'], 'picture.image params');
      return handlers.pictureImage(parsePictureImage(params));
    case 'security.get':
      assertOnlyKeys(params, [], 'security.get params');
      return handlers.securityGet();
    case 'security.set':
      assertOnlyKeys(params, ['requiresPasswordForSave'], 'security.set params');
      if (typeof params.requiresPasswordForSave !== 'boolean') {
        throw new Error('requiresPasswordForSave must be a boolean');
      }
      return handlers.securitySet({ requiresPasswordForSave: params.requiresPasswordForSave });
    case 'author.get':
      assertOnlyKeys(params, [], 'author.get params');
      return handlers.authorGet();
    case 'author.set':
      assertOnlyKeys(params, ['name', 'creator'], 'author.set params');
      if (typeof params.name !== 'string' || params.name.length > 255) {
        throw new Error('author.set name must be a string of at most 255 characters');
      }
      if (params.creator !== undefined && typeof params.creator !== 'boolean') {
        throw new Error('author.set creator must be a boolean');
      }
      return handlers.authorSet({ name: params.name, creator: params.creator === true });
    case 'theme.get':
      assertOnlyKeys(params, [], 'theme.get params');
      return handlers.themeGet();
    case 'theme.set':
      assertOnlyKeys(params, ['name', 'map'], 'theme.set params');
      return handlers.themeSet(parseThemeSet(params));
    case 'shape.create':
      assertOnlyKeys(params, ['page', 'xMm', 'yMm', 'widthMm', 'heightMm', 'kind', 'roundRate', 'paths', 'flipX', 'flipY', 'arrow', 'fill', 'line', 'lineWidthPt', 'description'], 'shape.create params');
      return handlers.shapeCreate(parseShapeCreate(params));
    case 'shape.list':
      assertOnlyKeys(params, [], 'shape.list params');
      return handlers.shapeList();
    case 'shape.selected': return handlers.shapeSelected();
    case 'shape.select':
      assertOnlyKeys(params, ['items'], 'shape.select params');
      return handlers.shapeSelect(parseShapeRefs(params));
    case 'shape.update':
      assertOnlyKeys(params, ['items', 'select'], 'shape.update params');
      return handlers.shapeUpdate(parseShapeUpdate(params));
    case 'shape.delete':
      assertOnlyKeys(params, ['items'], 'shape.delete params');
      return handlers.shapeDelete(parseShapeRefs(params));
    case 'shape.editText':
      assertOnlyKeys(params, ['sec', 'para', 'ci'], 'shape.editText params');
      return handlers.shapeEditText(parseShapeRef(params));
    case 'shape.group':
      assertOnlyKeys(params, ['items'], 'shape.group params');
      return handlers.shapeGroup(parseShapeRefs(params));
    case 'shape.ungroup':
      assertOnlyKeys(params, ['sec', 'para', 'ci'], 'shape.ungroup params');
      return handlers.shapeUngroup(parseShapeRef(params));
    case 'shape.image':
      assertOnlyKeys(params, ['sec', 'para', 'ci'], 'shape.image params');
      return handlers.shapeImage(parseShapeRef(params));
    case 'shape.setTyping':
      assertOnlyKeys(params, ['on'], 'shape.setTyping params');
      return handlers.shapeSetTyping(parseShapeTyping(params));
    case 'chart.insert':
      assertOnlyKeys(params, ['png', 'widthMm', 'heightMm', 'description'], 'chart.insert params');
      return handlers.chartInsert(parseChartInsert(params));
    case 'chart.selected': return handlers.chartSelected();
    case 'chart.replace':
      assertOnlyKeys(params, ['png', 'description', 'widthMm', 'heightMm'], 'chart.replace params');
      return handlers.chartReplace(parseChartReplace(params));
    case 'text.insert':
      assertOnlyKeys(params, ['section', 'paragraph', 'offset', 'text'], 'text.insert params');
      return handlers.textInsert(parseTextInsert(params));
    case 'markdown.setRules':
      assertOnlyKeys(params, ['enabled'], 'markdown.setRules params');
      return handlers.markdownSetRules(parseMarkdownRules(params));
    case 'text.insertBlocks':
      assertOnlyKeys(params, ['blocks'], 'text.insertBlocks params');
      return handlers.textInsertBlocks(parseInsertBlocks(params));
    case 'code.blocks': return handlers.codeBlocks();
    case 'code.context': return handlers.codeContext();
    case 'code.setLanguage': {
      assertOnlyKeys(params, ['section', 'paragraph', 'lang'], 'code.setLanguage params');
      const range = parseBodyRange({ section: params.section, paragraph: params.paragraph, start: 0, end: 0 });
      if (typeof params.lang !== 'string') throw new Error('lang must be a string');
      return handlers.codeSetLanguage({ section: range.section, paragraph: range.paragraph, lang: sanitizeLanguage(params.lang) });
    }
    case 'code.paint':
      assertOnlyKeys(params, ['section', 'paragraphs'], 'code.paint params');
      return handlers.codePaint(parseCodePaint(params));
    default: throw new Error(`Unknown method: ${method}`);
  }
}
