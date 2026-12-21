//! Płynne szkło: shader, który bierze to, co już jest narysowane pod spodem,
//! załamuje to na krawędziach jak soczewka, rozszczepia kolory, mrozi i dodaje refleksy.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};

use eframe::egui::{self, Color32, Pos2, Rect, Shape, Ui, vec2};
use eframe::{egui_glow, glow, glow::HasContext};

use crate::theme;

#[derive(Clone, Copy)]
pub struct Glass {
    pub radius: f32,
    /// jak mocno szkło jest zabarwione (0 = czyste)
    pub tint: f32,
    /// promień zmrożenia w punktach
    pub blur: f32,
    pub fade: f32,
    pub press: f32,
    /// szkła z tej samej grupy dzielą jeden zrzut tego, co pod spodem
    pub group: u8,
}

impl Glass {
    pub fn group(mut self, group: u8) -> Glass {
        self.group = group;
        self
    }

    pub fn bar(radius: f32) -> Glass {
        Glass { radius, tint: 0.22, blur: 3.0, fade: 1.0, press: 0.0, group: 2 }
    }

    pub fn sheet(radius: f32) -> Glass {
        Glass { radius, tint: 0.70, blur: 14.0, fade: 1.0, press: 0.0, group: 3 }
    }

    /// Cała tafla okna: prawie czysta, załamuje to, co pod spodem, przy krawędziach.
    pub fn window(tint: f32, blur: f32) -> Glass {
        Glass { radius: 9.0, tint, blur, fade: 1.0, press: 0.0, group: 0 }
    }
}

struct Gpu {
    program: glow::Program,
    vao: glow::VertexArray,
    copy: glow::Texture,
    size: [i32; 2],
    /// (przebieg, grupa) ostatniego zrzutu
    snap: Option<(u64, u8)>,
    /// osobny zrzut samego tła (pod panelem bocznym), odświeżany tylko po jego zmianie
    still: glow::Texture,
    still_key: Option<u64>,
    uniforms: [Option<glow::UniformLocation>; 10],
}

/// Numer wersji tła pod szkłem; zmiana oznacza, że trzeba zrobić nowy zrzut.
pub static STILL: AtomicU64 = AtomicU64::new(0);

static GPU: LazyLock<Mutex<Option<Option<Gpu>>>> = LazyLock::new(Default::default);

const VERTEX: &str = r#"
uniform vec2 u_screen;
uniform vec4 u_quad;
void main() {
    vec2 corner = vec2(float(gl_VertexID & 1), float(gl_VertexID >> 1));
    vec2 p = u_quad.xy + corner * u_quad.zw;
    gl_Position = vec4(p / u_screen * 2.0 - 1.0, 0.0, 1.0);
}
"#;

const FRAGMENT: &str = r#"
uniform sampler2D u_back;
uniform vec2 u_screen;
uniform vec4 u_rect;    // lewy dolny róg i rozmiar w pikselach
uniform vec4 u_shape;   // promień, barwienie, zanikanie, nacisk
uniform float u_blur;
uniform float u_pass; // 0 = sam cień (z mieszaniem), 1 = szkło (zastępuje piksele)
uniform vec2 u_pointer;
uniform float u_scale;  // pikseli na punkt
uniform float u_dark;
out vec4 color;

float box(vec2 p, vec2 half_size, float r) {
    vec2 q = abs(p) - half_size + r;
    return length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - r;
}

float lod_of(float radius) {
    return radius < 1.5 ? 0.0 : log2(max(radius * 0.7, 1.0));
}

vec4 frost(vec2 at, float radius) {
    float lod = lod_of(radius);
    vec4 sum = textureLod(u_back, at / u_screen, lod);
    if (radius < 1.5) {
        return sum;
    }
    for (int i = 0; i < 8; i++) {
        float a = float(i) * 2.39996;
        float r = sqrt((float(i) + 0.5) / 8.0) * radius;
        sum += textureLod(u_back, (at + vec2(cos(a), sin(a)) * r) / u_screen, lod);
    }
    return sum / 9.0;
}

void main() {
    vec2 frag = gl_FragCoord.xy;
    vec2 half_size = u_rect.zw * 0.5;
    vec2 center = u_rect.xy + half_size;
    vec2 p = frag - center;
    float r = min(u_shape.x * u_scale, min(half_size.x, half_size.y));
    float d = box(p, half_size, r);
    vec4 orig = textureLod(u_back, frag / u_screen, 0.0);

    // cień pod szkłem
    float ds = box(p + vec2(0.0, 5.0 * u_scale), half_size, r);
    float shadow = mix(0.10, 0.28, u_dark) * exp(-pow(max(ds, 0.0) / (10.0 * u_scale), 2.0)) * u_shape.z;
    if (u_pass < 0.5) {
        if (d <= 0.0 || shadow < 0.003) {
            discard;
        }
        color = vec4(0.0, 0.0, 0.0, shadow);
        return;
    }
    float cover = clamp(0.5 - d, 0.0, 1.0) * u_shape.z;
    if (cover <= 0.0) {
        discard;
    }

    vec2 e = vec2(1.0, 0.0);
    vec2 n = vec2(box(p + e.xy, half_size, r) - box(p - e.xy, half_size, r),
                  box(p + e.yx, half_size, r) - box(p - e.yx, half_size, r));
    n = length(n) > 0.0 ? normalize(n) : vec2(0.0);

    // soczewka: przy brzegu profil ćwierćkola mocno zagina światło
    float bevel = min(22.0 * u_scale, min(half_size.x, half_size.y));
    float edge = clamp(1.0 + d / bevel, 0.0, 1.0);
    float bend = 1.0 - sqrt(max(1.0 - edge * edge, 0.0));
    vec2 base = center + p * (1.0 - 0.025 * (1.0 - edge));
    vec2 shift = -n * bend * bevel * 1.5;
    float soft = u_blur * u_scale * (1.0 - 0.8 * bend);
    vec4 mid = frost(base + shift, soft);
    float lod = lod_of(soft);
    vec3 col = vec3(textureLod(u_back, (base + shift * 1.16) / u_screen, lod).r, mid.g,
                    textureLod(u_back, (base + shift * 0.84) / u_screen, lod).b);
    float alpha = mid.a;

    // żywość kolorów i barwienie zależne od motywu
    float luma = dot(col, vec3(0.299, 0.587, 0.114));
    col = clamp(mix(vec3(luma), col, 1.25), 0.0, 1.0);
    vec3 tint = mix(vec3(0.97, 0.975, 1.0), vec3(0.085, 0.09, 0.12), u_dark);
    float amount = u_shape.y;
    // pod przezroczystym oknem szkło musi się samo trochę zabarwić, inaczej zniknie
    float k = amount + (1.0 - amount) * (1.0 - alpha) * 0.55;
    col = mix(col, tint, k);
    alpha = mix(alpha, 1.0, k);

    // refleksy: światło z góry po lewej, przechyla się w stronę kursora
    vec2 to_mouse = u_pointer - center;
    vec2 light = normalize(vec2(-0.55, 0.85) + 0.7 * to_mouse / (length(to_mouse) + 200.0 * u_scale));
    float rim = smoothstep(-1.8 * u_scale, -0.2, d);
    float facing = dot(n, light);
    float spec = rim * (0.20 + 0.85 * pow(max(facing, 0.0), 2.0) + 0.55 * pow(max(-facing, 0.0), 2.0));
    spec += bend * 0.16 * max(facing, 0.0) + bend * 0.05;
    spec *= mix(1.0, 0.62, u_dark);
    float near = length(frag - u_pointer) / (90.0 * u_scale);
    spec += exp(-near * near) * (0.05 + 0.16 * u_shape.w);
    col += vec3(spec);
    alpha = clamp(alpha + spec, 0.0, 1.0);

    color = mix(orig, vec4(min(col, vec3(1.0)), alpha), cover);
}
"#;

unsafe fn build(painter: &egui_glow::Painter) -> Result<Gpu, String> {
    let gl = painter.gl();
    let head = egui_glow::ShaderVersion::get(gl).version_declaration();
    unsafe {
        let program = gl.create_program()?;
        for (kind, source) in [(glow::VERTEX_SHADER, VERTEX), (glow::FRAGMENT_SHADER, FRAGMENT)] {
            let shader = gl.create_shader(kind)?;
            gl.shader_source(shader, &format!("{head}\nprecision highp float;\n{source}"));
            gl.compile_shader(shader);
            if !gl.get_shader_compile_status(shader) {
                return Err(gl.get_shader_info_log(shader));
            }
            gl.attach_shader(program, shader);
            gl.delete_shader(shader);
        }
        gl.link_program(program);
        if !gl.get_program_link_status(program) {
            return Err(gl.get_program_info_log(program));
        }
        let copy = gl.create_texture()?;
        let still = gl.create_texture()?;
        // adresy zmiennych shadera pobieramy raz, nie przy każdym szkle
        let uniforms = ["u_back", "u_screen", "u_quad", "u_rect", "u_shape", "u_blur", "u_pointer", "u_scale", "u_dark", "u_pass"]
            .map(|name| gl.get_uniform_location(program, name));
        Ok(Gpu { program, vao: gl.create_vertex_array()?, copy, size: [0, 0], snap: None, still, still_key: None, uniforms })
    }
}

unsafe fn draw(gpu: &mut Gpu, info: &egui::PaintCallbackInfo, painter: &egui_glow::Painter, rect: Rect, glass: Glass, pointer: Pos2, dark: bool, pass: u64, still: Option<u64>) {
    let gl = painter.gl();
    let [w, h] = [info.screen_size_px[0] as i32, info.screen_size_px[1] as i32];
    let s = info.pixels_per_point;
    let px = [rect.left() * s, h as f32 - rect.bottom() * s, rect.width() * s, rect.height() * s];
    unsafe {
        gl.active_texture(glow::TEXTURE0);
        if gpu.size != [w, h] {
            gpu.size = [w, h];
            gpu.snap = None;
            gpu.still_key = None;
            for texture in [gpu.copy, gpu.still] {
                gl.bind_texture(glow::TEXTURE_2D, Some(texture));
                gl.tex_image_2d(glow::TEXTURE_2D, 0, glow::RGBA8 as i32, w, h, 0, glow::RGBA, glow::UNSIGNED_BYTE, glow::PixelUnpackData::Slice(None));
                for (name, value) in [
                    (glow::TEXTURE_MIN_FILTER, glow::LINEAR_MIPMAP_LINEAR),
                    (glow::TEXTURE_MAG_FILTER, glow::LINEAR),
                    (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
                    (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
                    // więcej poziomów niż 4 żadne mrożenie nie czyta
                    (glow::TEXTURE_MAX_LEVEL, 4),
                ] {
                    gl.tex_parameter_i32(glow::TEXTURE_2D, name, value as i32);
                }
            }
        }
        // jeden zrzut na grupę szkieł w klatce: to samo tło widzą wszystkie kapsuły
        let stale = match still {
            Some(key) => gpu.still_key.replace(key) != Some(key),
            None => gpu.snap.replace((pass, glass.group)) != Some((pass, glass.group)),
        };
        gl.bind_texture(glow::TEXTURE_2D, Some(if still.is_some() { gpu.still } else { gpu.copy }));
        if stale {
            gl.copy_tex_sub_image_2d(glow::TEXTURE_2D, 0, 0, 0, 0, 0, w, h);
            gl.generate_mipmap(glow::TEXTURE_2D);
        }

        gl.viewport(0, 0, w, h);
        gl.use_program(Some(gpu.program));
        gl.bind_vertex_array(Some(gpu.vao));
        let [back, screen, quad, area, style, blur, mouse, scale, night, step] = &gpu.uniforms;
        gl.uniform_1_i32(back.as_ref(), 0);
        gl.uniform_2_f32(screen.as_ref(), w as f32, h as f32);
        let pad = 30.0 * s;
        gl.uniform_4_f32(quad.as_ref(), px[0] - pad, px[1] - pad, px[2] + 2.0 * pad, px[3] + 2.0 * pad);
        gl.uniform_4_f32(area.as_ref(), px[0], px[1], px[2], px[3]);
        gl.uniform_4_f32(style.as_ref(), glass.radius, glass.tint, glass.fade, glass.press);
        gl.uniform_1_f32(blur.as_ref(), glass.blur);
        gl.uniform_2_f32(mouse.as_ref(), pointer.x * s, h as f32 - pointer.y * s);
        gl.uniform_1_f32(scale.as_ref(), s);
        gl.uniform_1_f32(night.as_ref(), if dark { 1.0 } else { 0.0 });
        // najpierw cień (z mieszaniem, nie psuje sąsiednich szkieł), potem samo szkło
        gl.enable(glow::BLEND);
        gl.blend_func(glow::ONE, glow::ONE_MINUS_SRC_ALPHA);
        gl.uniform_1_f32(step.as_ref(), 0.0);
        gl.draw_arrays(glow::TRIANGLE_STRIP, 0, 4);
        gl.disable(glow::BLEND);
        gl.uniform_1_f32(step.as_ref(), 1.0);
        gl.draw_arrays(glow::TRIANGLE_STRIP, 0, 4);
    }
}

/// Kształt szkła do wstawienia w malarza, który nie przycina (cień wychodzi poza prostokąt).
pub fn shape(ctx: &egui::Context, rect: Rect, glass: Glass) -> Shape {
    if theme::mono() {
        let v = if theme::dark() { (14, 56) } else { (255, 200) };
        let radius = glass.radius.min(14.0);
        let fill = Color32::from_gray(v.0).gamma_multiply(glass.fade);
        let edge = egui::Stroke::new(1.0, Color32::from_gray(v.1).gamma_multiply(glass.fade));
        return Shape::Vec(vec![
            Shape::rect_filled(rect, radius, fill),
            Shape::rect_stroke(rect, radius, edge, egui::StrokeKind::Inside),
        ]);
    }
    // tło pod panelem bocznym (grupa 0) zmienia się tylko z motywem i ustawieniami
    let still = (glass.group == 0).then(|| STILL.load(Ordering::Relaxed));
    let pointer = ctx.input(|i| i.pointer.latest_pos()).unwrap_or(Pos2::new(-1000.0, -1000.0));
    let dark = theme::dark();
    let pass = ctx.cumulative_pass_nr();
    let callback = egui_glow::CallbackFn::new(move |info, painter| {
        let Ok(mut gpu) = GPU.lock() else { return };
        let gpu = gpu.get_or_insert_with(|| unsafe {
            build(painter).map_err(|e| eprintln!("shader szkła: {e}")).ok()
        });
        if let Some(gpu) = gpu {
            unsafe { draw(gpu, &info, painter, rect, glass, pointer, dark, pass, still) }
        }
    });
    Shape::Callback(egui::PaintCallback { rect: ctx.content_rect(), callback: Arc::new(callback) })
}

/// Tafla szkła w tym miejscu (wszystko narysowane później leży na niej).
pub fn paint(ui: &Ui, rect: Rect, glass: Glass) {
    let painter = ui.ctx().layer_painter(ui.layer_id());
    painter.add(shape(ui.ctx(), rect, glass));
}

/// Sprężyste pojawianie się: zwraca (postęp 0..1, skala z lekkim przestrzeleniem).
fn appear(ui: &Ui, id: egui::Id) -> (f32, f32) {
    let ctx = ui.ctx();
    let (now, frame) = (ctx.input(|i| i.time), ctx.cumulative_frame_nr());
    let start = ctx.data_mut(|d| {
        let entry = d.get_temp_mut_or::<(f64, u64)>(id, (now, frame));
        if frame > entry.1 + 1 {
            entry.0 = now;
        }
        entry.1 = frame;
        entry.0
    });
    let t = ((now - start) as f32 / 0.42).clamp(0.0, 1.0);
    if t < 1.0 {
        ctx.request_repaint();
    }
    let spring = 1.0 - (-7.0 * t).exp() * (9.0 * t).cos() * (1.0 - t);
    (t, spring)
}

/// Menu, okienko lub dymek na gęstym szkle, rozwijający się z góry.
pub fn sheet<R>(ui: &mut Ui, id: &str, radius: f32, margin: f32, add: impl FnOnce(&mut Ui) -> R) -> R {
    let (t, spring) = appear(ui, egui::Id::NULL.with(("sheet", id)));
    let painter = ui.ctx().layer_painter(ui.layer_id());
    let slot = painter.add(Shape::Noop);
    let out = egui::Frame::new().inner_margin(margin).show(ui, |ui| {
        ui.set_opacity(((t - 0.12) * 3.0).clamp(0.0, 1.0));
        add(ui)
    });
    let full = out.response.rect;
    let size = vec2(full.width() * (0.72 + 0.28 * spring), full.height() * (0.35 + 0.65 * spring));
    let rect = Rect::from_min_size(Pos2::new(full.center().x - size.x / 2.0, full.top()), size);
    let glass = Glass { fade: (t * 5.0).min(1.0), ..Glass::sheet(radius) };
    painter.set(slot, shape(ui.ctx(), rect, glass));
    out.inner
}

/// Delikatna, nieszklana karta na treść.
pub fn card(ui: &Ui, rect: Rect, radius: f32) {
    let fill = if theme::dark() { Color32::from_white_alpha(9) } else { Color32::from_white_alpha(120) };
    ui.painter().rect_filled(rect, radius, fill);
}
