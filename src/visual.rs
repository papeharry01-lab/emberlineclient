//! Background shader. Drawn at quarter resolution (1/16 of the pixels), then stretched.
//! The image is all soft gradients, so the stretch is invisible.
use std::sync::{Arc, Mutex};

use eframe::{egui, egui_glow, glow::{self, HasContext}};

const SCALE: i32 = 4;

const VERT: &str = "#version 330 core
out vec2 uv;
void main() {
    uv = vec2((gl_VertexID << 1) & 2, gl_VertexID & 2);
    gl_Position = vec4(uv * 2.0 - 1.0, 0.0, 1.0);
}";

const FRAG: &str = "#version 330 core
in vec2 uv;
out vec4 color;
uniform float t;
uniform vec3 a;
uniform vec3 b;
float band(float y, float speed, float freq) {
    float wave = y + 0.10 * sin(uv.x * freq + t * speed) + 0.05 * sin(uv.x * freq * 2.3 - t * speed * 1.7);
    float d = uv.y - wave;
    return exp(-d * d * 60.0);
}
void main() {
    float curtain = 0.75 + 0.25 * sin(uv.x * 38.0 + 2.0 * sin(uv.x * 7.0 + t * 0.2));
    vec3 c = mix(vec3(0.05, 0.04, 0.06), b * 0.35, uv.y);
    c += a * band(0.55, 0.23, 3.1) * 0.45 * curtain;
    c += b * band(0.36, -0.17, 4.3) * 0.35 * curtain;
    c += mix(a, b, 0.5) * band(0.74, 0.11, 2.2) * 0.20;
    color = vec4(c, 1.0);
}";

struct Gl {
    program: glow::Program,
    vao: glow::VertexArray,
    fbo: glow::Framebuffer,
    tex: glow::Texture,
    size: (i32, i32),
}

#[derive(Clone, Default)]
pub struct Aurora(Arc<Mutex<Option<Gl>>>);

unsafe fn build(gl: &glow::Context) -> Result<Gl, String> {
    unsafe {
        let program = gl.create_program()?;
        for (kind, src) in [(glow::VERTEX_SHADER, VERT), (glow::FRAGMENT_SHADER, FRAG)] {
            let s = gl.create_shader(kind)?;
            gl.shader_source(s, src);
            gl.compile_shader(s);
            if !gl.get_shader_compile_status(s) {
                return Err(gl.get_shader_info_log(s));
            }
            gl.attach_shader(program, s);
            gl.delete_shader(s);
        }
        gl.link_program(program);
        if !gl.get_program_link_status(program) {
            return Err(gl.get_program_info_log(program));
        }
        Ok(Gl { program, vao: gl.create_vertex_array()?, fbo: gl.create_framebuffer()?, tex: gl.create_texture()?, size: (0, 0) })
    }
}

impl Aurora {
    pub fn paint(&self, painter: &egui::Painter, rect: egui::Rect, time: f32, a: [f32; 3], b: [f32; 3]) {
        let state = self.0.clone();
        let callback = egui_glow::CallbackFn::new(move |info, p| {
            let gl = p.gl();
            let mut guard = state.lock().unwrap();
            unsafe {
                if guard.is_none() {
                    match build(gl) {
                        Ok(g) => *guard = Some(g),
                        Err(e) => return eprintln!("shader: {e}"),
                    }
                }
                let Some(g) = guard.as_mut() else { return };
                let v = info.viewport_in_pixels();
                let size = ((v.width_px / SCALE).max(1), (v.height_px / SCALE).max(1));
                if size != g.size {
                    gl.bind_texture(glow::TEXTURE_2D, Some(g.tex));
                    gl.tex_image_2d(glow::TEXTURE_2D, 0, glow::RGBA8 as i32, size.0, size.1, 0, glow::RGBA, glow::UNSIGNED_BYTE, glow::PixelUnpackData::Slice(None));
                    gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, glow::LINEAR as i32);
                    gl.bind_framebuffer(glow::FRAMEBUFFER, Some(g.fbo));
                    gl.framebuffer_texture_2d(glow::FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::TEXTURE_2D, Some(g.tex), 0);
                    g.size = size;
                }
                gl.bind_framebuffer(glow::FRAMEBUFFER, Some(g.fbo));
                gl.disable(glow::SCISSOR_TEST);
                gl.disable(glow::BLEND);
                gl.viewport(0, 0, size.0, size.1);
                gl.use_program(Some(g.program));
                gl.bind_vertex_array(Some(g.vao));
                gl.uniform_1_f32(gl.get_uniform_location(g.program, "t").as_ref(), time);
                gl.uniform_3_f32_slice(gl.get_uniform_location(g.program, "a").as_ref(), &a);
                gl.uniform_3_f32_slice(gl.get_uniform_location(g.program, "b").as_ref(), &b);
                gl.draw_arrays(glow::TRIANGLES, 0, 3);

                gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(g.fbo));
                gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, p.intermediate_fbo());
                gl.blit_framebuffer(0, 0, size.0, size.1, v.left_px, v.from_bottom_px, v.left_px + v.width_px, v.from_bottom_px + v.height_px, glow::COLOR_BUFFER_BIT, glow::LINEAR);
                gl.bind_framebuffer(glow::FRAMEBUFFER, p.intermediate_fbo());
                gl.enable(glow::SCISSOR_TEST);
                gl.enable(glow::BLEND);
            }
        });
        painter.add(egui::PaintCallback { rect, callback: Arc::new(callback) });
    }
}

/// Two accent colours from the cover: the most vivid pixel, and the most vivid one of a different hue.
pub fn palette(rgb: &image::RgbImage) -> ([f32; 3], [f32; 3]) {
    let score = |p: &[f32; 3]| {
        let max = p[0].max(p[1]).max(p[2]);
        let min = p[0].min(p[1]).min(p[2]);
        (max - min) * 0.8 + max * 0.2
    };
    let pixels: Vec<[f32; 3]> = rgb.pixels().step_by(37).map(|p| [p[0] as f32 / 255.0, p[1] as f32 / 255.0, p[2] as f32 / 255.0]).collect();
    let best = |v: &mut dyn Iterator<Item = &[f32; 3]>| v.max_by(|x, y| score(x).total_cmp(&score(y))).copied();
    let a = best(&mut pixels.iter()).unwrap_or([0.9, 0.5, 0.6]);
    let far = |p: &&[f32; 3]| (0..3).map(|i| (p[i] - a[i]).abs()).sum::<f32>() > 0.5;
    let b = best(&mut pixels.iter().filter(far)).unwrap_or([a[2], a[0], a[1]]);
    (a, b)
}
