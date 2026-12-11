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

void wm_glue_install(void)
{
    WPEViewClass *klass = g_type_class_ref(WPE_TYPE_VIEW_HEADLESS);
    orig_render_buffer = klass->render_buffer;
    klass->render_buffer = render_buffer;
    klass->set_cursor_from_name = set_cursor_from_name;
}
