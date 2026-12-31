//! The rounded corners of a window that draws its own frame on Linux.
//!
//! Port origin: `DefaultWindowHelper::updateRoundingOverlay`
//! (`lib_ui/ui/platform/ui_platform_window.cpp`): an overlay over the whole window multiplies
//! what is painted in its corners by a rounded rectangle (`CompositionMode_DestinationIn`).

use std::sync::{Arc, Mutex, PoisonError};

use eframe::{egui_glow, glow};
use egui::{Id, LayerId, Order};
use glow::HasContext as _;
use tg_ui::tg_style::st;

const VERTEX: &str = "
void main() {
    vec2 corner = vec2(float((gl_VertexID << 1) & 2), float(gl_VertexID & 2));
    gl_Position = vec4(corner * 2.0 - 1.0, 0.0, 1.0);
}
";

const FRAGMENT: &str = "
uniform vec2 u_center;
uniform float u_radius;
out vec4 f_color;
void main() {
    float far = distance(gl_FragCoord.xy, u_center);
    f_color = vec4(0.0, 0.0, 0.0, clamp(u_radius + 0.5 - far, 0.0, 1.0));
}
";

/// The program that cuts the corners, built with the first frame that needs it.
#[derive(Clone, Copy)]
struct CornerProgram {
    program: glow::Program,
    vertices: glow::VertexArray,
}

#[derive(Clone, Copy, Default)]
enum ProgramState {
    #[default]
    NotBuilt,
    Ready(CornerProgram),
    /// The driver refused the program: the corners stay square.
    Refused,
}

/// Cuts the corners of the window it is painted in.
#[derive(Clone, Default)]
pub struct RoundCorners {
    program: Arc<Mutex<ProgramState>>,
}

/// Whether the window can be see-through in its corners (`WindowMarginsSupported`): on Windows
/// the system rounds them.
#[must_use]
pub const fn window_has_round_corners() -> bool {
    cfg!(target_os = "linux")
}

impl RoundCorners {
    /// Adds the cut over all layers of this frame, unless the window fills the screen.
    pub fn paint(&self, ctx: &egui::Context) {
        let fills_screen = ctx.input(|i| {
            i.viewport().maximized.unwrap_or(false) || i.viewport().fullscreen.unwrap_or(false)
        });
        if !window_has_round_corners() || fills_screen {
            return;
        }
        let program = Arc::clone(&self.program);
        // `Radius()` of the window helper.
        let radius = st::call_radius.0 as f32;
        let callback = egui_glow::CallbackFn::new(move |info, painter| {
            let mut state = program.lock().unwrap_or_else(PoisonError::into_inner);
            if matches!(*state, ProgramState::NotBuilt) {
                *state = build(painter.gl()).map_or(ProgramState::Refused, ProgramState::Ready);
            }
            if let ProgramState::Ready(program) = *state {
                cut(
                    painter.gl(),
                    program,
                    info.screen_size_px,
                    (radius * info.pixels_per_point).round(),
                );
            }
        });
        let layer = LayerId::new(Order::Debug, Id::unique("tg_window_round_corners"));
        ctx.layer_painter(layer).add(egui::PaintCallback {
            rect: ctx.viewport_rect(),
            callback: Arc::new(callback),
        });
    }
}

fn build(gl: &glow::Context) -> Option<CornerProgram> {
    let version = egui_glow::ShaderVersion::get(gl);
    if !version.is_new_shader_interface() {
        return None;
    }
    let precision = if version.is_embedded() {
        "precision highp float;"
    } else {
        ""
    };
    // SAFETY: called from a paint callback, where the context of `gl` is current; every object
    // is made by this context and deleted once when something fails.
    unsafe {
        let program = gl.create_program().ok()?;
        let mut linked = true;
        for (kind, source) in [
            (glow::VERTEX_SHADER, VERTEX),
            (glow::FRAGMENT_SHADER, FRAGMENT),
        ] {
            let Ok(shader) = gl.create_shader(kind) else {
                linked = false;
                break;
            };
            let source = format!("{}\n{precision}\n{source}", version.version_declaration());
            gl.shader_source(shader, &source);
            gl.compile_shader(shader);
            linked &= gl.get_shader_compile_status(shader);
            gl.attach_shader(program, shader);
            // It goes together with the program.
            gl.delete_shader(shader);
        }
        if linked {
            gl.link_program(program);
            linked = gl.get_program_link_status(program);
        }
        let vertices = if linked {
            gl.create_vertex_array().ok()
        } else {
            None
        };
        let Some(vertices) = vertices else {
            tracing::warn!("The corners of the window stay square: no program for them");
            gl.delete_program(program);
            return None;
        };
        Some(CornerProgram { program, vertices })
    }
}

fn cut(gl: &glow::Context, corners: CornerProgram, screen: [u32; 2], radius: f32) {
    let (Ok(width), Ok(height)) = (i32::try_from(screen[0]), i32::try_from(screen[1])) else {
        return;
    };
    let side = radius as i32;
    if side <= 0 || width < 2 * side || height < 2 * side {
        return;
    }
    // SAFETY: called from a paint callback, where the context of `gl` is current; the program
    // and the vertex array are of this context. egui sets its own state again after it.
    unsafe {
        gl.disable(glow::SCISSOR_TEST);
        gl.use_program(Some(corners.program));
        gl.bind_vertex_array(Some(corners.vertices));
        // What is there times the alpha of the rounded rectangle.
        gl.blend_func(glow::ZERO, glow::SRC_ALPHA);
        let center = gl.get_uniform_location(corners.program, "u_center");
        let radius_at = gl.get_uniform_location(corners.program, "u_radius");
        gl.uniform_1_f32(radius_at.as_ref(), radius);
        for (left, center_x) in [(0, radius), (width - side, width as f32 - radius)] {
            for (bottom, center_y) in [(0, radius), (height - side, height as f32 - radius)] {
                gl.viewport(left, bottom, side, side);
                gl.uniform_2_f32(center.as_ref(), center_x, center_y);
                gl.draw_arrays(glow::TRIANGLES, 0, 3);
            }
        }
        gl.bind_vertex_array(None);
    }
}
