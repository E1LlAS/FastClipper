//! Native LiquidGlass renderer. All controls share one GL program and the
//! egui-managed wallpaper. No readback, offscreen captures or per-button images.
use super::{Optical, Room};
use eframe::{
    egui_glow::{CallbackFn, Painter},
    glow::{self, HasContext},
};
use egui::{PaintCallback, PaintCallbackInfo, Rect, Shape};
use std::cell::RefCell;
use std::sync::Arc;

const VERTEX: &str = r#"
uniform vec4 viewport;
out vec2 pixel;
void main(){
    vec2 uv=vec2(float(gl_VertexID&1),float(gl_VertexID>>1));
    pixel=viewport.xy+uv*viewport.zw;
    gl_Position=vec4((uv-.5)*vec2(2.,-2.),0.,1.);
}
"#;
const FRAGMENT: &str = include_str!("liquid.frag");

#[derive(Clone, Copy)]
pub(super) struct Pass {
    pub room: Room,
    pub rect: Rect,
    pub radius: f32,
    pub optics: Optical,
    pub kind: i32,
    pub grade: [f32; 4],
    pub tint: [f32; 4],
    pub selected: f32,
    pub shadow: f32,
}

impl Pass {
    pub(super) fn shape(self, fallback: egui::Color32) -> Shape {
        if PIPE.with(|cell| matches!(cell.borrow().as_ref(), Some(Err(_)))) {
            return Shape::rect_filled(self.rect, self.radius as u8, fallback);
        }
        let margin = if self.kind >= 0 {
            self.rect.height().min(48.) * 0.46
        } else {
            1.
        };
        let rect = self.rect.expand(margin);
        Shape::Callback(PaintCallback {
            rect,
            callback: Arc::new(CallbackFn::new(move |info, painter| {
                self.draw(info, painter)
            })),
        })
    }

    fn draw(&self, info: PaintCallbackInfo, painter: &Painter) {
        let Some(texture) = painter.texture(self.room.texture) else {
            return;
        };
        let gl = painter.gl();
        let px = info.viewport_in_pixels();
        if px.width_px <= 0 || px.height_px <= 0 {
            return;
        }
        let scale = info.pixels_per_point;
        let viewport = [
            px.left_px as f32 / scale,
            (info.screen_size_px[1] as i32 - px.from_bottom_px - px.height_px) as f32 / scale,
            px.width_px as f32 / scale,
            px.height_px as f32 / scale,
        ];
        // Respect animated egui layer transforms. Clip rectangles can reduce
        // the GPU viewport on any edge without moving the optical centre.
        let margin = if self.kind >= 0 {
            self.rect.height().min(48.) * 0.46
        } else {
            1.
        };
        let zoom = info.viewport.height() / self.rect.expand(margin).height();
        let center = info.viewport.center();
        let half = self.rect.size() * (0.5 * zoom);
        let room = self.room;
        let bias = ((room.pixels.x / room.extent.x).min(room.pixels.y / room.extent.y) / scale)
            .max(0.02)
            .log2()
            - 0.66;
        let uniforms = [
            viewport,
            [center.x, center.y, half.x, half.y],
            [
                room.origin.x,
                room.origin.y,
                room.extent.x.recip(),
                room.extent.y.recip(),
            ],
            [bias, self.radius * zoom, self.selected, self.shadow],
            self.grade,
            self.optics.motion,
            self.optics.pointer,
            self.optics.flow,
            self.tint,
        ];
        PIPE.with(|cell| {
            let mut slot = cell.borrow_mut();
            let entry = slot.get_or_insert_with(|| {
                let program = Pipeline::create(gl);
                if let Err(error) = &program {
                    crate::diagnostics::record(format_args!("Liquid Glass · OpenGL · {error}"));
                }
                program
            });
            let Ok(pipe) = entry else { return };
            // SAFETY: egui invokes the callback on its own rendering thread,
            // with its context current and the supplied texture still alive.
            // No FBO/scissor/blend state is changed. egui restores its bindings.
            unsafe {
                gl.use_program(Some(pipe.program));
                gl.bind_vertex_array(Some(pipe.vao));
                gl.active_texture(glow::TEXTURE0);
                gl.bind_texture(glow::TEXTURE_2D, Some(texture));
                gl.uniform_1_i32(pipe.kind.as_ref(), self.kind);
                for (location, value) in pipe.locations.iter().zip(uniforms) {
                    gl.uniform_4_f32_slice(location.as_ref(), &value);
                }
                gl.draw_arrays(glow::TRIANGLE_STRIP, 0, 4);
                gl.bind_vertex_array(None);
                gl.use_program(None);
            }
        });
    }
}

// The app renders a single native viewport. All GL resources are created
// lazily on the render thread and explicitly released by Root::on_exit.
thread_local! {
    static PIPE:RefCell<Option<Result<Pipeline,&'static str>>> =const {RefCell::new(None)};
}

struct Pipeline {
    program: glow::Program,
    vao: glow::VertexArray,
    locations: [Option<glow::UniformLocation>; 9],
    kind: Option<glow::UniformLocation>,
}

impl Pipeline {
    fn create(gl: &glow::Context) -> Result<Self, &'static str> {
        let version = gl.version();
        let header = if version.is_embedded {
            "#version 300 es\nprecision highp float;\nprecision highp int;\n"
        } else if version.major > 3 || (version.major == 3 && version.minor >= 2) {
            "#version 150\n"
        } else {
            "#version 130\n"
        };
        // SAFETY: the renderer owns the current GL context for the duration
        // of this call. Failed compiles and partial links are cleaned up here.
        unsafe {
            let program = gl.create_program().map_err(|_| "создание программы")?;
            for (stage, source) in [
                (glow::VERTEX_SHADER, VERTEX),
                (glow::FRAGMENT_SHADER, FRAGMENT),
            ] {
                let shader = match gl.create_shader(stage) {
                    Ok(s) => s,
                    Err(_) => {
                        gl.delete_program(program);
                        return Err("создание шейдера");
                    }
                };
                gl.shader_source(shader, &format!("{header}{source}"));
                gl.compile_shader(shader);
                if !gl.get_shader_compile_status(shader) {
                    let msg = if stage == glow::VERTEX_SHADER { "вершинный шейдер" } else { "фрагментный шейдер" };
                    gl.delete_shader(shader);
                    gl.delete_program(program);
                    return Err(msg);
                }
                gl.attach_shader(program, shader);
                gl.delete_shader(shader);
            }
            gl.link_program(program);
            if !gl.get_program_link_status(program) {
                let msg = "компоновка программы";
                gl.delete_program(program);
                return Err(msg);
            }
            let vao = match gl.create_vertex_array() {
                Ok(v) => v,
                Err(_) => {
                    gl.delete_program(program);
                    return Err("создание VAO");
                }
            };
            let locations = [
                "viewport", "box", "crop", "settings", "grade", "motion", "pointer", "flow", "dye",
            ]
            .map(|name| gl.get_uniform_location(program, name));
            let kind = gl.get_uniform_location(program, "kind");
            gl.use_program(Some(program));
            gl.uniform_1_i32(gl.get_uniform_location(program, "wall").as_ref(), 0);
            gl.use_program(None);
            Ok(Self {
                program,
                vao,
                locations,
                kind,
            })
        }
    }
}

pub(crate) fn shutdown_glass(gl: &glow::Context) {
    PIPE.with(|cell| {
        if let Some(Ok(p)) = cell.borrow_mut().take() {
            // SAFETY: called at eframe shutdown before the native context is dropped.
            unsafe {
                gl.delete_vertex_array(p.vao);
                gl.delete_program(p.program);
            }
        }
    });
}
