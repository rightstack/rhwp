/**
 * @rhwp/editor — HWP 에디터를 iframe으로 임베드
 *
 * 사용법:
 *   import { createEditor } from '@rhwp/editor';
 *   const editor = await createEditor('#container');
 *   await editor.loadFile(buffer, 'document.hwp');
 *
 * 본 제품은 한글과컴퓨터의 한글 문서 파일(.hwp) 공개 문서를 참고하여 개발하였습니다.
 */

import { EditorTransport } from './transport.js';
import {
  assertCapability,
  validateApplyTextCommand,
  validateBodyParagraphTarget,
  validateDocumentState,
  validateDocumentChangedEvent,
  validateFocusTargetResult,
  validateRevertTextCommand,
  validateSelectionContext,
  validateTextCommandReceipt,
} from './document-agent-contract.js';

const DEFAULT_STUDIO_URL = 'https://edwardkim.github.io/rhwp/';

/**
 * HWP 에디터를 생성하여 지정된 컨테이너에 마운트합니다.
 *
 * @param container - CSS 셀렉터 또는 HTMLElement
 * @param options - 에디터 옵션
 * @returns RhwpEditor 인스턴스
 *
 * @example
 * ```javascript
 * const editor = await createEditor('#editor');
 * await editor.loadFile(hwpBuffer, 'sample.hwp');
 * console.log(await editor.pageCount());
 * ```
 */
export async function createEditor(container, options = {}) {
  const el = typeof container === 'string'
    ? document.querySelector(container)
    : container;

  if (!el) {
    throw new Error(`Container not found: ${container}`);
  }

  let studioUrl = options.studioUrl || DEFAULT_STUDIO_URL;
  if (options.renderer !== undefined) {
    if (!['auto', 'canvas2d', 'canvaskit'].includes(options.renderer)) {
      throw new TypeError(`Unsupported renderer: ${options.renderer}`);
    }
    const resolvedStudioUrl = new URL(studioUrl, document.baseURI);
    resolvedStudioUrl.searchParams.set('renderer', options.renderer);
    studioUrl = resolvedStudioUrl.href;
  }

  // iframe 생성
  const iframe = document.createElement('iframe');
  iframe.src = studioUrl;
  iframe.style.width = options.width || '100%';
  iframe.style.height = options.height || '100%';
  iframe.style.border = 'none';
  iframe.allow = 'clipboard-read; clipboard-write';
  el.appendChild(iframe);

  // iframe 로드 대기
  await new Promise((resolve) => {
    iframe.addEventListener('load', resolve, { once: true });
  });

  // WASM 초기화 대기 (ready 메서드로 확인)
  let transport;
  try {
    transport = new EditorTransport(iframe, studioUrl, {
      requestTimeoutMs: options.requestTimeoutMs,
      handshakeTimeoutMs: options.handshakeTimeoutMs,
    });
    await transport.connect();
    const editor = new RhwpEditor(iframe, transport);
    await editor._waitReady();
    return editor;
  } catch (error) {
    transport?.destroy();
    iframe.remove();
    throw error;
  }
}

/**
 * HWP 에디터 인스턴스
 *
 * iframe 내부의 rhwp-studio와 postMessage로 통신합니다.
 */
export class RhwpEditor {
  constructor(iframe, transport) {
    this._iframe = iframe;
    this._transport = transport;
    this._documentChangedListeners = new Set();
    this._offDocumentChanged = null;
    this._lastDocumentEpoch = null;
    this._lastDocumentChangeSeq = null;
  }

  /**
   * iframe에 요청을 보내고 응답을 기다립니다.
   * @internal
   */
  _request(method, params = {}) {
    return this._transport.request(method, params);
  }

  /** WASM 초기화 완료 대기 @internal */
  async _waitReady() {
    for (let i = 0; i < 30; i++) {
      try {
        const result = await this._request('ready');
        if (result) return;
      } catch {
        // 아직 준비 안 됨 — 재시도
      }
      await new Promise((r) => setTimeout(r, 500));
    }
    throw new Error('Editor initialization timeout');
  }

  /**
   * HWP 파일을 로드합니다.
   *
   * @param data - HWP 파일의 ArrayBuffer 또는 Uint8Array
   * @param fileName - 파일 이름 (선택)
   * @param options - 로드 옵션 (선택)
   * @param options.skipUnsavedGuard - 미저장 변경 확인 없이 문서 교체
   * @param options.suppressDialogs - 로드 후 안내창(HWPX 검증, 로컬 글꼴 감지) 없이 열기.
   *   임베드 환경에서 안내창의 사용자 선택을 기다리느라 loadFile 응답이 지연/교착되는
   *   것을 방지한다. 검증 경고는 '그대로 열기'로 처리되고, 글꼴은 웹 대체 글꼴로 표시된다.
   * @returns { pageCount: number }
   *
   * @example
   * ```javascript
   * const resp = await fetch('document.hwp');
   * const buffer = await resp.arrayBuffer();
   * const result = await editor.loadFile(buffer, 'document.hwp');
   * console.log(`${result.pageCount}페이지`);
   * ```
   */
  async loadFile(data, fileName = 'document.hwp', options = {}) {
    const result = await this._request('loadFile', {
      data,
      fileName,
      skipUnsavedGuard: options.skipUnsavedGuard === true,
      suppressDialogs: options.suppressDialogs === undefined || options.suppressDialogs === true,
      // [lily] 열기 암호(document-password-v1) — 줄 때만 싣는다
      ...(typeof options.password === 'string' ? { password: options.password } : {}),
    });
    this._lastDocumentEpoch = null;
    this._lastDocumentChangeSeq = null;
    return result;
  }

  /**
   * 현재 문서의 페이지 수를 반환합니다.
   * @returns 페이지 수
   */
  async pageCount() {
    return this._request('pageCount');
  }

  /**
   * 특정 페이지를 SVG 문자열로 렌더링합니다.
   * @param page - 0부터 시작하는 페이지 번호
   * @param options - [lily] `{ profile: 'print' }` = 조판 부호 등 화면 전용 표시 없이
   * @returns SVG 문자열
   */
  async getPageSvg(page = 0, options = {}) {
    return this._request('getPageSvg', options.profile ? { page, profile: options.profile } : { page });
  }

  /**
   * 선택된 renderer와 페이지별 CanvasKit readiness 진단을 반환합니다.
   * @param page - 0부터 시작하는 페이지 번호
   */
  async getRendererDiagnostics(page = 0) {
    if (!Number.isSafeInteger(page) || page < 0) {
      throw new TypeError('page must be a non-negative safe integer');
    }
    if (!this._transport.supports('renderer-diagnostics-v1')) {
      throw new Error('Renderer diagnostics v1 is not supported by this Studio');
    }
    const result = await this._request('getRendererDiagnostics', { page });
    if (result?.schemaVersion !== 1 || result?.page?.index !== page) {
      throw new Error('Studio returned invalid renderer diagnostics v1');
    }
    return result;
  }

  /** 현재 문자의 layout/paint font 결정 계보를 bounded trace로 반환합니다. */
  async getFontDecisionTrace(page = 0, options = {}) {
    if (!Number.isSafeInteger(page) || page < 0) {
      throw new TypeError('page must be a non-negative safe integer');
    }
    const maxCharacters = options.maxCharacters ?? 1024;
    if (!Number.isSafeInteger(maxCharacters) || maxCharacters < 1 || maxCharacters > 4096) {
      throw new TypeError('maxCharacters must be a safe integer in 1..=4096');
    }
    if (!this._transport.supports('font-decision-trace-v1')) {
      throw new Error('Font decision trace v1 is not supported by this Studio');
    }
    const result = await this._request('getFontDecisionTrace', {
      page,
      limits: { maxCharacters },
    });
    if (result?.schemaVersion !== 1 || result?.scope?.pageIndex !== page
      || !Array.isArray(result?.records)) {
      throw new Error('Studio returned invalid font decision trace v1');
    }
    return result;
  }

  /**
   * 현재 문서를 HWP 바이너리로 내보냅니다.
   * @returns {Promise<Uint8Array>} HWP 파일 bytes
   */
  async exportHwp(options = {}) {
    // [lily] options.password = 암호 문서로 저장(document-password-v1)
    const result = await this._request('exportHwp',
      typeof options.password === 'string' ? { password: options.password } : {});
    return result instanceof Uint8Array ? result : new Uint8Array(result || []);
  }

  /**
   * 현재 문서를 HWPX(ZIP+XML) 바이너리로 내보냅니다.
   * @returns {Promise<Uint8Array>} HWPX 파일 bytes
   */
  async exportHwpx(options = {}) {
    const result = await this._request('exportHwpx',
      typeof options.password === 'string' ? { password: options.password } : {});
    return result instanceof Uint8Array ? result : new Uint8Array(result || []);
  }

  /** 현재 문서를 HML(XML) 바이너리로 내보냅니다. */
  async exportHml() {
    const result = await this._request('exportHml');
    return result instanceof Uint8Array ? result : new Uint8Array(result || []);
  }

  /** 현재 문서의 HML 저장 가능 여부와 blocker를 반환합니다. */
  async getHmlSaveState() {
    return this._request('getHmlSaveState');
  }

  /**
   * HWP 직렬화 + 자기 재로드 검증 메타데이터를 반환합니다 (#178).
   *
   * 검증 메타데이터만 반환하며, 실제 HWP bytes 가 필요하면 `exportHwp()` 를 별도 호출하세요.
   *
   * @returns {Promise<{bytesLen: number, pageCountBefore: number, pageCountAfter: number, recovered: boolean}>}
   */
  async exportHwpVerify() {
    return this._request('exportHwpVerify');
  }

  /**
   * 내보내기 바이트의 영속화(업로드/핸드오프) 완료를 스튜디오에 통지합니다.
   *
   * dirty 상태를 해제하고 자동복구 draft의 IndexedDB 삭제 "완료"까지 기다린 뒤
   * resolve합니다 — resolve 이후 창을 닫아도 안전합니다. 업로드 실패 시에는
   * 호출하지 마세요(백업 draft가 보존되어야 합니다).
   *
   * 스튜디오가 `notify-saved-v1` capability를 광고하지 않으면(구버전 또는
   * legacy 폴백 연결) 요청을 보내지 않고 명시적으로 실패합니다.
   *
   * @param fileName - 호스트가 저장에 사용한 파일 이름 (선택)
   * @returns {Promise<{ ok: true, wasDirty: boolean }>}
   */
  async notifySaved(fileName) {
    if (!this._transport.supports('notify-saved-v1')) {
      throw new Error('notifySaved is not supported by this Studio');
    }
    const params = typeof fileName === 'string' && fileName.length > 0 ? { fileName } : {};
    return this._request('notifySaved', params);
  }

  /** 현재 문서의 에이전트 명령 fence와 SHA-256 상태를 반환합니다. */
  async getDocumentState() {
    assertCapability(this._transport, 'document-state-v1');
    const state = validateDocumentState(await this._request('getDocumentState'));
    this._rememberDocumentVersion(state.documentEpoch, state.changeSeq);
    return state;
  }

  /** 현재 캐럿/선택을 body paragraph exact target으로 정규화해 반환합니다. */
  async getSelectionContext() {
    assertCapability(this._transport, 'selection-context-v1');
    const selection = validateSelectionContext(await this._request('getSelectionContext'));
    this._rememberDocumentVersion(selection.documentEpoch, selection.changeSeq);
    return selection;
  }

  /** exact preimage fence를 검증하고 한 Studio 트랜잭션으로 문단 전체를 교체합니다. */
  async applyTextCommand(command) {
    assertCapability(this._transport, 'document-agent-command-v1');
    const validCommand = validateApplyTextCommand(command);
    const receipt = validateTextCommandReceipt(await this._request('applyTextCommand', {
      command: validCommand,
    }));
    this._rememberDocumentVersion(receipt.documentEpoch, receipt.afterChangeSeq);
    return receipt;
  }

  /** 가장 최근에 성공한 exact command를 한 Studio 트랜잭션으로 되돌립니다. */
  async revertTextCommand(command) {
    assertCapability(this._transport, 'document-agent-command-v1');
    const validCommand = validateRevertTextCommand(command);
    const receipt = validateTextCommandReceipt(await this._request('revertTextCommand', {
      command: validCommand,
    }));
    this._rememberDocumentVersion(receipt.documentEpoch, receipt.afterChangeSeq);
    return receipt;
  }

  /** exact body paragraph target으로 캐럿과 뷰포트를 이동합니다. */
  async focusTarget(target) {
    assertCapability(this._transport, 'target-navigation-v1');
    const validTarget = validateBodyParagraphTarget(target);
    return validateFocusTargetResult(await this._request('focusTarget', {
      target: validTarget,
    }));
  }

  /** agent apply/revert가 commit된 뒤 strict v1 변경 이벤트를 구독합니다. */
  onDocumentChanged(listener) {
    assertCapability(this._transport, 'document-change-events-v1');
    if (typeof listener !== 'function') throw new TypeError('listener must be a function');
    this._documentChangedListeners.add(listener);
    if (!this._offDocumentChanged) {
      this._offDocumentChanged = this._transport.on('documentChanged', (payload) => {
        let event;
        try {
          event = validateDocumentChangedEvent(payload);
        } catch {
          return;
        }
        if (!this._isFreshDocumentEvent(event.documentEpoch, event.changeSeq)) return;
        this._rememberDocumentVersion(event.documentEpoch, event.changeSeq);
        for (const subscriber of this._documentChangedListeners) {
          try { subscriber(event); } catch { /* 한 listener가 다른 listener를 막지 않는다. */ }
        }
      });
    }
    return () => {
      this._documentChangedListeners.delete(listener);
      if (this._documentChangedListeners.size === 0) {
        this._offDocumentChanged?.();
        this._offDocumentChanged = null;
      }
    };
  }

  _isFreshDocumentEvent(epoch, changeSeq) {
    if (this._lastDocumentEpoch === null) return true;
    if (epoch !== this._lastDocumentEpoch) return epoch > this._lastDocumentEpoch;
    return this._lastDocumentChangeSeq === null || changeSeq > this._lastDocumentChangeSeq;
  }

  _rememberDocumentVersion(epoch, changeSeq) {
    if (this._lastDocumentEpoch === null || epoch > this._lastDocumentEpoch) {
      this._lastDocumentEpoch = epoch;
      this._lastDocumentChangeSeq = changeSeq;
      return;
    }
    if (epoch === this._lastDocumentEpoch
        && (this._lastDocumentChangeSeq === null || changeSeq > this._lastDocumentChangeSeq)) {
      this._lastDocumentChangeSeq = changeSeq;
    }
  }

  /**
   * iframe 엘리먼트를 반환합니다.
   */
  get element() {
    return this._iframe;
  }

  // ── 브리지 표면 (studio 자동화·플러그인·창 제어) ─────────────────

  /**
   * studio 의 커맨드·메뉴를 다룹니다.
   *
   * `list()` 는 레지스트리 전체이고 `menuModel()` 은 실제 메뉴 구조입니다 — 같지 않습니다.
   * 메뉴에 없는 커맨드(컨텍스트 메뉴·단축키 전용)도 실행할 수 있습니다.
   */
  get commands() {
    return {
      list: () => this._request('automation.list'),
      menuModel: () => this._request('automation.menuModel'),
      isEnabled: (id) => this._request('automation.isEnabled', { id }),
      /**
       * 커맨드 실행. 대화상자를 여는 커맨드는 기본 거절(`needs-dialog`)이다 —
       * 자동화가 그것을 열면 사람이 누를 때까지 응답이 멈춘다.
       * 사용자가 앞에 있는 통합에서는 `{ allowDialog: true }` 로 푼다.
       */
      execute: (id, params, options = {}) => this._request('automation.execute', {
        id, params, allowDialog: options.allowDialog === true,
      }),
      context: () => this._request('automation.context'),
    };
  }

  /** 플러그인을 올리고 내립니다. 올릴 수 있는 이름은 studio 가 정합니다(allowlist). */
  get plugins() {
    return {
      list: () => this._request('plugin.list'),
      load: (id) => this._request('plugin.load', { id }),
      unload: (id) => this._request('plugin.unload', { id }),
      invoke: (id, method, args = []) => this._request('plugin.invoke', { id, method, args }),
    };
  }

  /**
   * HwpCtrl API — studio 가 들고 있는 **그 문서**를 조작합니다.
   *
   * `hwpctrl` 플러그인이 올라와 있어야 합니다(`plugins.load('hwpctrl')`).
   */
  get hwpctrl() {
    const invoke = (method, args) =>
      this._request('plugin.invoke', { id: 'hwpctrl', method: 'invoke', args: [method, args] });
    return {
      call: invoke,
      /**
       * 여러 호출을 **한 메시지·한 트랜잭션**으로 보냅니다. undo 도 1스텝입니다.
       *
       * 콜백은 부모에서 실행되지 않습니다 — 호출을 기록해 배열로 직렬화한 뒤 한 번에 보냅니다.
       * 함수 문자열을 iframe 에서 평가하는 경로는 만들지 않습니다.
       */
      batch: (build) => {
        const ops = [];
        const recorder = new Proxy({}, {
          get: (_t, name) => (...args) => { ops.push({ m: String(name), a: args }); return recorder; },
        });
        if (typeof build === 'function') build(recorder);
        else if (Array.isArray(build)) ops.push(...build);
        return this._request('plugin.invoke', { id: 'hwpctrl', method: 'batch', args: [ops] });
      },
      exportBytes: (format) =>
        this._request('plugin.invoke', { id: 'hwpctrl', method: 'exportBytes', args: [format] }),
      undo: () => this._request('plugin.invoke', { id: 'hwpctrl', method: 'undo', args: [] }),
      redo: () => this._request('plugin.invoke', { id: 'hwpctrl', method: 'redo', args: [] }),
    };
  }

  /**
   * 글꼴 — 호스트가 자기 글꼴 선택기를 그릴 때 씁니다.
   *
   * `document()` 는 문서 글꼴 표(DocInfo)만 읽습니다(본문 순회 없음). `activate()` 는 studio 에 번들된
   * 웹 글꼴을 적재하고 실제 적재를 확인한 뒤에만 `ok` 입니다. `apply()` 는 선택 영역(또는 캐럿 대기 서식)에
   * 글꼴을 적용합니다.
   */
  get fonts() {
    return {
      document: () => this._request('fonts.document'),
      status: (names) => this._request('fonts.status', { names }),
      activate: (name) => this._request('fonts.activate', { name }),
      current: () => this._request('fonts.current'),
      apply: (name) => this._request('fonts.apply', { name }),
    };
  }

  /**
   * 서식 값 — 호스트가 자기 서식 패널(값 칸·단추 눌림)을 그릴 때 씁니다.
   *
   * 값은 pt·% 로 통일합니다(여백·들여쓰기·문단 간격·글자 크기 = pt, 줄 간격 = Percent 면 %, 그 외 pt).
   * 쓰기는 studio 서식 줄·정렬 단추와 같은 길이라 실행 취소 기록에 남습니다.
   */
  get format() {
    return {
      get: () => this._request('format.get'),
      setChar: (props) => this._request('format.setChar', { props }),
      setPara: (props) => this._request('format.setPara', { props }),
    };
  }

  /**
   * [lily] 문단 스타일 — `list()` = 문서 스타일 목록 + 캐럿 문단 스타일. 적용은
   * `commands.execute('format:apply-style', { styleId })`(studio 서식 줄 스타일 칸과 같은 명령, 실행 취소 기록).
   */
  get style() {
    return {
      list: () => this._request('style.list'),
    };
  }

  /** 상태 표시줄 값 — `caret()` = 캐럿의 단·줄(쪽 안)·칸. 본문 문단이 아니면 null */
  get status() {
    return {
      caret: () => this._request('status.caret'),
    };
  }

  /**
   * 본문 문단 안 [start, end) 글자를 고르고 화면을 그 자리로 옮깁니다(찾기 결과 등).
   * 오프셋은 문단 오프셋입니다. 범위가 문단을 넘으면 `selected: false`.
   */
  selectRange(range) {
    return this._request('select.range', { range });
  }

  /**
   * 메모 — 호스트 메모 패널용. `insert()` 는 캐럿(선택이 있으면 그 시작)에 빈 범위 메모를 넣고,
   * `edit()` 는 메모 번호로 글을 바꿉니다. 둘 다 실행 취소에 남습니다. 메모는 문서 화면에 그려지지 않습니다.
   */
  get memo() {
    return {
      insert: (text, author = '') => this._request('memo.insert', { text, author }),
      edit: (memoIndex, text) => this._request('memo.edit', { memoIndex, text }),
    };
  }

  /**
   * [lily] 누름틀 — `insert({ name?, guide?, memo?, editable? })` 는 캐럿(선택이 있으면 그 시작)에 빈 누름틀을 넣고(안내문이 보인다),
   * `list()` 는 문서의 누름틀을, `set(target, value)` 는 fieldId 또는 이름(+ occurrence)으로 값을 넣습니다.
   * 넣기 · 값 넣기는 실행 취소 한 단계입니다.
   */
  get field() {
    return {
      insert: (field = {}) => this._request('field.insert', field),
      list: () => this._request('field.list', {}),
      set: (target, value) => this._request('field.set', { ...target, value }),
    };
  }

  /**
   * 표 — `insert()` 는 캐럿(선택이 있으면 그 시작) 자리에 표를 만들고 `cells[행][열]` 의 글을 칸에 넣습니다.
   * 실행 취소 한 단계입니다. 캐럿이 본문 문단이 아니면(표 안·머리말 등) ok: false. 캐럿은 표 다음 문단의 처음으로 갑니다.
   */
  /**
   * [lily] 쪽 바탕색 — `setFill(color)`: 캐럿이 있는 구역의 종이 전체에 #rrggbb 를 깐다(null 이면 없앤다). 실행 취소 한 단계.
   */
  get page() {
    return { setFill: (color) => this._request('page.setFill', { color }) };
  }

  /**
   * [lily] 꾸밈 도형 — `insert({ kind, xMm, yMm, widthMm, heightMm, fill, transparency? })`: 종이 기준 자리에, 글 뒤로,
   * 테두리 없이 놓는다(kind = ellipse · rectangle · star). 캐럿이 본문 문단이 아니면 ok: false. 실행 취소 한 단계.
   */
  get shape() {
    return { insert: (shape) => this._request('shape.insert', shape) };
  }

  /**
   * [lily] 차트(그림 + 그림 설명에 실은 `lily-chart:` 정의) — `insert({ png(base64), widthMm, heightMm, description })`,
   * `selected()`(고른 개체가 차트 그림이면 { description, widthMm, heightMm }, 아니면 null), `replace({ png, description, widthMm?, heightMm? })`.
   */
  /**
   * [lily] 떠 있는 그림 — `insert({ png(base64), widthMm, heightMm, xMm?, yMm?, rotationDeg?, description?, page? })`: 글 앞으로, 종이 기준 자리(생략하면
   * 캐럿 구역 글 영역 한가운데, page 를 주면 그 쪽 기준 + 그 자리 아래 글에 닻)에 넣고 고른다. 투명도는 PNG 알파에 담는다.
   * `list({ descriptionPrefix? })` · `selected()` · `select({ items })` · `update({ items, select? })` · `delete({ items })` · `image({ sec, para, ci })` —
   * 호스트가 그린 떠 있는 그림을 호스트 UI 로 고친다(바꿈은 실행 취소 한 단계).
   */
  get picture() {
    return {
      insert: (req) => this._request('picture.insert', req),
      list: (req = {}) => this._request('picture.list', req),
      selected: () => this._request('picture.selected', {}),
      select: (req) => this._request('picture.select', req),
      update: (req) => this._request('picture.update', req),
      delete: (req) => this._request('picture.delete', req),
      image: (ref) => this._request('picture.image', ref),
    };
  }

  /**
   * [lily] 본문 도형 — `create({ page, xMm, yMm, widthMm, heightMm, kind, roundRate?, paths?, flipX?, flipY?, arrow?, fill?, line?, lineWidthPt?, description? })`
   * (글 앞으로 떠 있게 넣고 고른다) · `list()` · `selected()` · `select({ items })` · `update({ items, select? })` · `delete({ items })` ·
   * `editText(ref)` · `group({ items })` · `ungroup(ref)` · `setTyping({ on })`(고른 채 치는 글자 = 도형 글) · `image(ref)`(도형 하나만 그린 SVG data URL). 바꿈은 실행 취소 한 단계.
   */
  get shapes() {
    return {
      create: (req) => this._request('shape.create', req),
      list: () => this._request('shape.list', {}),
      selected: () => this._request('shape.selected', {}),
      select: (req) => this._request('shape.select', req),
      update: (req) => this._request('shape.update', req),
      delete: (req) => this._request('shape.delete', req),
      editText: (ref) => this._request('shape.editText', ref),
      group: (req) => this._request('shape.group', req),
      ungroup: (ref) => this._request('shape.ungroup', ref),
      setTyping: (req) => this._request('shape.setTyping', req),
      image: (ref) => this._request('shape.image', ref),
    };
  }

  get chart() {
    return {
      insert: (req) => this._request('chart.insert', req),
      selected: () => this._request('chart.selected', {}),
      replace: (req) => this._request('chart.replace', req),
    };
  }

  get table() {
    return {
      // [lily] look = { widthsMm?, heightsMm?, format?, cellPaddingMm?, headerRow? } — 칸 너비 · 줄 높이 · 범위별 꾸밈(바탕 · 테두리 · 맞춤 · 글자) · 칸 안 여백 · 제목 줄(첫 행 제목 칸 + 반복)
      insert: (rows, cols, cells, look) => this._request('table.insert', { rows, cols, ...(cells !== undefined && { cells }), ...(look ?? {}) }),
      // [lily] 칸 바탕색 — cellFill(): 캐럿 칸 { inTable, color } · setCellFill(color): 셀 블록(없으면 캐럿 칸)에 #rrggbb(null = 없앰), 실행 취소 한 단계
      cellFill: () => this._request('table.cellFill', {}),
      setCellFill: (color) => this._request('table.setCellFill', { color }),
      // [lily] 호스트 표 덧그림·도구 줄(rhwp-studio/src/embed/table-ui-ops.ts) — 쪽 좌표 = 확대 1 의 px, 바꿈은 실행 취소 한 단계
      gridAt: (req) => this._request('table.gridAt', req),
      state: () => this._request('table.state', {}),
      bandRects: (req) => this._request('table.bandRects', req),
      select: (req) => this._request('table.select', req),
      insertAt: (req) => this._request('table.insertAt', req),
      deleteLines: (req) => this._request('table.deleteLines', req),
      move: (req) => this._request('table.move', req),
      setBorders: (req) => this._request('table.setBorders', req),
      setCellAlign: (req) => this._request('table.setCellAlign', req),
      setHeaderRow: (req) => this._request('table.setHeaderRow', req),
      // [lily 2] 머리 띠 수 칸 · 경계 끌기 · 표 크기 · 투명 선 · 레이아웃 갈래(셀 크기 · 표 안 여백 · 글 방향 · 셀 나누기 · 원래대로)
      setCount: (req) => this._request('table.setCount', req),
      resizeLine: (req) => this._request('table.resizeLine', req),
      resize: (req) => this._request('table.resize', req),
      setGridlines: (req) => this._request('table.setGridlines', req),
      setCellSize: (req) => this._request('table.setCellSize', req),
      setPadding: (req) => this._request('table.setPadding', req),
      setTextDirection: (req) => this._request('table.setTextDirection', req),
      splitCells: (req) => this._request('table.splitCells', req),
      resetStyle: () => this._request('table.resetStyle', {}),
      // [lily 3] 표 스타일(lily-docs 카드 + 옵션 여섯) — 칸마다 직접 꾸밈 + 표 개체 설명문 표지
      setStyle: (req) => this._request('table.setStyle', req),
      // [lily 3] F5 셀 선택 단계 켜고 끄기(끄면 점 · 상태 글 감춤, F5 반복 없음, 방향키 = 옮기기 · Shift = 넓히기)
      setCellPhases: (req) => this._request('table.setCellPhases', req),
    };
  }

  /**
   * 본문 위치(구역·문단·글자 오프셋)에 글을 넣습니다. `\n` 마다 문단을 나눕니다. 실행 취소 한 단계입니다.
   * 좌표가 본문 문단 밖이면 `{ ok: false }`.
   */
  insertText(position) {
    return this._request('text.insert', position);
  }

  /**
   * 캐럿(선택이 있으면 그 자리를 바꿈)에 블록을 문단 하나씩 넣습니다 — 스타일(개요 1~3·코드)·굵게·코드 언어까지
   * 실행 취소 한 단계. 캐럿이 본문 문단이 아니면 `{ ok: false, reason: 'not-body' }`.
   */
  insertBlocks(blocks) {
    return this._request('text.insertBlocks', { blocks });
  }

  /** 마크다운 입력 규칙(`# `~`### `·`**굵게**`·```언어 + Enter). 기본 꺼짐 */
  get markdown() {
    return {
      setRules: (enabled) => this._request('markdown.setRules', { enabled }),
    };
  }

  /** [lily] 문서 암호 상태(document-password-v1) — 암호 문자열은 studio 가 보관하지 않는다 */
  get security() {
    return {
      get: () => this._request('security.get'),
      set: (requiresPasswordForSave) => this._request('security.set', { requiresPasswordForSave }),
    };
  }

  /** [lily] 저장 작성자(document-author-v1) — 문서 정보 작성자 · 마지막 저장한 사람. 빈 이름 = 남기지 않음 */
  get author() {
    return {
      get: () => this._request('author.get'),
      // options.creator = 지금 문서는 호스트가 만든 새 문서(작성자 칸도 이 이름) — 줄 때만 싣는다
      set: (name, options) => this._request('author.set', options?.creator ? { name, creator: true } : { name }),
    };
  }

  /** [lily] 문서 테마(색 메뉴 테마 고르기) — 이름 = 책갈피 `_lily_theme_<name>` */
  get theme() {
    return {
      get: () => this._request('theme.get'),
      set: (name, map) => this._request('theme.set', { name, map }),
    };
  }

  /** 코드 블록('코드' 스타일 문단 묶음, 언어 = 책갈피 `_lily_code_<lang>_<n>`) */
  get code() {
    return {
      blocks: () => this._request('code.blocks'),
      context: () => this._request('code.context'),
      setLanguage: (section, paragraph, lang) => this._request('code.setLanguage', { section, paragraph, lang }),
      paint: (section, paragraphs) => this._request('code.paint', { section, paragraphs }),
    };
  }

  /** 메뉴·툴바·상태표시줄 표시. 숨겨도 커맨드는 그대로 실행됩니다. */
  get chrome() {
    return {
      get: () => this._request('chrome.get'),
      set: (visibility) => this._request('chrome.set', { visibility }),
    };
  }

  /**
   * 에디터를 제거합니다.
   *
   * iframe 과 채널을 회수합니다. **다른 컨테이너로 옮기려면 destroy 후 다시 만들어야 합니다** —
   * iframe 을 DOM 이동시키면 브라우저가 문서를 재로드해 편집 상태가 사라집니다.
   */
  destroy() {
    this._offDocumentChanged?.();
    this._offDocumentChanged = null;
    this._documentChangedListeners.clear();
    this._transport.destroy();
    this._iframe.remove();
  }
}

/**
 * studio 인스턴스를 만들어 컨테이너에 심습니다.
 *
 * `createEditor` 의 상위 집합입니다 — 같은 것을 만들고, 플러그인 로드와 창 제어 초기값을
 * 함께 처리합니다.
 *
 * @example
 * ```javascript
 * const studio = await createStudio('#app', { plugins: ['hwpctrl'], chrome: { menu: false } });
 * await studio.hwpctrl.batch(h => { h.SetTextFile('안녕', 'TEXT', ''); });
 * ```
 */
export async function createStudio(container, options = {}) {
  const studio = await createEditor(container, options);
  try {
    if (options.chrome) await studio.chrome.set(options.chrome);
    for (const id of options.plugins ?? []) await studio.plugins.load(id);
  } catch (error) {
    studio.destroy();
    throw error;
  }
  return studio;
}
