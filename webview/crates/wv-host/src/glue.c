/* WPE headless 뷰의 가상 함수 두 개를 바꿔 끼운다 (headless 타입은 final 이라 상속할 수 없다).
 *  - render_buffer: 픽셀을 꺼내 Rust(wm_rs_frame)에 넘긴 뒤 원래 함수를 부른다 (60Hz 타이밍·버퍼 반납은 원래 로직)
 *  - set_cursor_from_name: Rust(wm_rs_cursor)에 넘긴다 (headless 는 구현이 없다)
 * 판단은 하지 않는다. 나머지는 모두 Rust (main.rs). */

#include <wpe/wpe-platform.h>
#include <wpe/headless/wpe-headless.h>

extern void wm_rs_frame(WPEView *view, const guint8 *data, gsize size, int width, int height);
extern void wm_rs_cursor(WPEView *view, const char *name);

static gboolean (*orig_render_buffer)(WPEView *, WPEBuffer *, const WPERectangle *, guint, GError **);

static gboolean render_buffer(WPEView *view, WPEBuffer *buffer, const WPERectangle *damage, guint n_damage,
                              GError **error)
{
    GError *err = NULL;
    GBytes *pixels = wpe_buffer_import_to_pixels(buffer, &err);
    if (pixels) {
        gsize size = 0;
        const guint8 *data = g_bytes_get_data(pixels, &size);
        /* (transfer none): 버퍼가 소유하므로 해제하지 않는다 */
        wm_rs_frame(view, data, size, wpe_buffer_get_width(buffer), wpe_buffer_get_height(buffer));
    } else {
        g_warning("wm-webview-host: wpe_buffer_import_to_pixels: %s", err ? err->message : "?");
        g_clear_error(&err);
    }
    return orig_render_buffer(view, buffer, damage, n_damage, error);
}

static void set_cursor_from_name(WPEView *view, const char *name)
{
    wm_rs_cursor(view, name);
}

/* ---- 입력기 컨텍스트 ----
 * 조합은 Windows 쪽 IME(Wine)가 하고, 결과(조합 중 문자열·확정 문자열)를 DLL 이 보내 온다.
 * 이 컨텍스트는 그 값을 보관하고 WebKit 이 듣는 시그널만 발생시킨다 (키 이벤트는 거르지 않는다).
 * headless 디스플레이에는 create_input_method_context 가 없어 "입력기 없음"이 쓰이므로 끼워 넣는다. */

extern void wm_rs_im_cursor_area(WPEView *view, int x, int y, int width, int height);

typedef struct {
    WPEInputMethodContext parent;
    char *preedit;
    guint cursor;
    gboolean active;
} WmIm;
typedef struct {
    WPEInputMethodContextClass parent_class;
} WmImClass;

G_DEFINE_TYPE(WmIm, wm_im, WPE_TYPE_INPUT_METHOD_CONTEXT)

static void wm_im_get_preedit_string(WPEInputMethodContext *ctx, gchar **text, GList **underlines, guint *cursor)
{
    WmIm *im = (WmIm *)ctx;
    const char *s = im->preedit ? im->preedit : "";
    if (text)
        *text = g_strdup(s);
    if (underlines) {
        glong n = g_utf8_strlen(s, -1);
        *underlines = n ? g_list_append(NULL, wpe_input_method_underline_new(0, (guint)n)) : NULL;
    }
    if (cursor)
        *cursor = im->cursor;
}

static gboolean wm_im_filter_key_event(WPEInputMethodContext *ctx, WPEEvent *event)
{
    (void)ctx;
    (void)event;
    return FALSE;
}

static void wm_im_set_cursor_area(WPEInputMethodContext *ctx, int x, int y, int w, int h)
{
    WPEView *view = wpe_input_method_context_get_view(ctx);
    if (view)
        wm_rs_im_cursor_area(view, x, y, w, h);
}

static void wm_im_finalize(GObject *obj)
{
    g_free(((WmIm *)obj)->preedit);
    G_OBJECT_CLASS(wm_im_parent_class)->finalize(obj);
}

static void wm_im_class_init(WmImClass *klass)
{
    G_OBJECT_CLASS(klass)->finalize = wm_im_finalize;
    WPEInputMethodContextClass *ic = WPE_INPUT_METHOD_CONTEXT_CLASS(klass);
    ic->get_preedit_string = wm_im_get_preedit_string;
    ic->filter_key_event = wm_im_filter_key_event;
    ic->set_cursor_area = wm_im_set_cursor_area;
}

static void wm_im_init(WmIm *im)
{
    (void)im;
}

static WPEInputMethodContext *create_input_method_context(WPEDisplay *display, WPEView *view)
{
    (void)display;
    WPEInputMethodContext *ctx = g_object_new(wm_im_get_type(), "view", view, NULL);
    /* 뷰 → 컨텍스트 (Rust 가 뷰로 찾는다). 컨텍스트 수명은 WebKit 이 쥔다 */
    g_object_set_data(G_OBJECT(view), "wm-im", ctx);
    return ctx;
}

static WmIm *im_of(WPEView *view)
{
    return view ? (WmIm *)g_object_get_data(G_OBJECT(view), "wm-im") : NULL;
}

/* 조합 중 문자열 (빈 문자열이면 조합 끝). cursor 는 글자 단위 */
void wm_im_set_preedit(WPEView *view, const char *text, guint cursor)
{
    WmIm *im = im_of(view);
    if (!im)
        return;
    gboolean empty = !text || !*text;
    if (empty && !im->active)
        return;
    if (!im->active) {
        im->active = TRUE;
        g_signal_emit_by_name(im, "preedit-started");
    }
    g_free(im->preedit);
    im->preedit = g_strdup(empty ? "" : text);
    im->cursor = cursor;
    g_signal_emit_by_name(im, "preedit-changed");
    if (empty) {
        im->active = FALSE;
        g_signal_emit_by_name(im, "preedit-finished");
    }
}

/* 확정 문자열 */
void wm_im_commit(WPEView *view, const char *text)
{
    WmIm *im = im_of(view);
    if (!im || !text)
        return;
    if (im->active)
        wm_im_set_preedit(view, "", 0);
    g_signal_emit_by_name(im, "committed", text);
}

/* 클립보드: headless 디스플레이에는 클립보드가 없어 페이지 복사·붙여넣기가 안 된다. 메모리 클립보드를 주고,
 * 페이지가 복사하면(is_local) Rust(wm_rs_clipboard_copied)에 텍스트를 넘겨 Windows 클립보드로 보낸다.
 * 붙여넣기 전에 Rust 가 wm_clipboard_set_text 로 Windows 클립보드 내용을 넣는다 (그때는 다시 보내지 않음). */
extern void wm_rs_clipboard_copied(const char *text);

typedef struct {
    WPEClipboard parent;
} WmClipboard;

typedef struct {
    WPEClipboardClass parent_class;
} WmClipboardClass;

G_DEFINE_TYPE(WmClipboard, wm_clipboard, WPE_TYPE_CLIPBOARD)

static gboolean clipboard_from_host = FALSE;

static void wm_clipboard_changed(WPEClipboard *cb, GPtrArray *formats, gboolean is_local, WPEClipboardContent *content)
{
    WPEClipboardClass *parent = WPE_CLIPBOARD_CLASS(wm_clipboard_parent_class);
    if (parent->changed)
        parent->changed(cb, formats, is_local, content);
    if (!is_local || clipboard_from_host || !formats)
        return;
    for (guint i = 0; i < formats->len; i++) {
        const char *f = g_ptr_array_index(formats, i);
        if (f && g_str_has_prefix(f, "text/plain")) {
            gsize size = 0;
            char *text = wpe_clipboard_read_text(cb, f, &size);
            if (text) {
                wm_rs_clipboard_copied(text);
                g_free(text);
            }
            return;
        }
    }
}

static void wm_clipboard_init(WmClipboard *cb)
{
    (void)cb;
}

static void wm_clipboard_class_init(WmClipboardClass *klass)
{
    WPE_CLIPBOARD_CLASS(klass)->changed = wm_clipboard_changed;
}

static WPEClipboard *get_clipboard(WPEDisplay *display)
{
    WPEClipboard *cb = g_object_get_data(G_OBJECT(display), "wm-clipboard");
    if (!cb) {
        cb = g_object_new(wm_clipboard_get_type(), "display", display, NULL);
        g_object_set_data_full(G_OBJECT(display), "wm-clipboard", cb, g_object_unref);
    }
    return cb;
}

void wm_clipboard_set_text(WPEDisplay *display, const char *text)
{
    WPEClipboardContent *content = wpe_clipboard_content_new();
    wpe_clipboard_content_set_text(content, text);
    clipboard_from_host = TRUE;
    wpe_clipboard_set_content(get_clipboard(display), content);
    clipboard_from_host = FALSE;
    wpe_clipboard_content_unref(content);
}

void wm_glue_install(void)
{
    WPEViewClass *klass = g_type_class_ref(WPE_TYPE_VIEW_HEADLESS);
    orig_render_buffer = klass->render_buffer;
    klass->render_buffer = render_buffer;
    klass->set_cursor_from_name = set_cursor_from_name;
    WPEDisplayClass *dk = g_type_class_ref(WPE_TYPE_DISPLAY_HEADLESS);
    dk->create_input_method_context = create_input_method_context;
    dk->get_clipboard = get_clipboard;
}
