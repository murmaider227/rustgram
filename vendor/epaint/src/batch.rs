//! Rustgram: this file is new. Fewer draw calls for the same picture.
//!
//! Upstream starts a mesh whenever the texture or the clip rectangle differs from the shape
//! before, so a list of rows with a text and an icon each is two meshes a row, and every mesh is
//! two buffer uploads and a draw call. Here a shape goes into an earlier mesh with its texture and
//! clip rectangle when nothing painted since then lies under or over it: triangles that do not
//! touch give the same pixels in any order.

use emath::{Rect, TSTransform};

use crate::{ClippedPrimitive, ClippedShape, Mesh, Primitive, Shape, Tessellator};

/// How many meshes back a shape looks for its own.
const LOOK_BACK: usize = 32;

#[derive(Default)]
pub(crate) struct Batcher {
    primitives: Vec<ClippedPrimitive>,
    /// What each of `primitives` covers on the screen.
    covers: Vec<Rect>,
}

impl Batcher {
    pub(crate) fn finish(self) -> Vec<ClippedPrimitive> {
        self.primitives
    }

    pub(crate) fn add(&mut self, tessellator: &mut Tessellator, clipped_shape: ClippedShape) {
        let ClippedShape {
            clip_rect,
            shape,
            transform_after_tessellation: transform,
        } = clipped_shape;
        if !clip_rect.is_positive() || !transform.is_valid() {
            return;
        }
        match shape {
            Shape::Noop => {}
            Shape::Vec(shapes) => {
                for shape in shapes {
                    self.add(
                        tessellator,
                        ClippedShape {
                            clip_rect,
                            shape,
                            transform_after_tessellation: transform,
                        },
                    );
                }
            }
            Shape::Callback(mut callback) => {
                callback.rect = transform * callback.rect;
                self.primitives.push(ClippedPrimitive {
                    clip_rect,
                    primitive: Primitive::Callback(callback),
                });
                self.covers.push(Rect::EVERYTHING);
            }
            shape => self.add_triangles(tessellator, clip_rect, transform, shape),
        }
    }

    fn add_triangles(
        &mut self,
        tessellator: &mut Tessellator,
        clip_rect: Rect,
        transform: TSTransform,
        shape: Shape,
    ) {
        // Two triangles may share the pixel their edges run through.
        let gap = 1.0 / tessellator.pixels_per_point();
        let (index, covered) = self
            .mesh_for(clip_rect, transform, &shape, gap)
            .unwrap_or_else(|| {
                self.push(clip_rect, Mesh::default(), Rect::NOTHING);
                (self.primitives.len() - 1, Rect::NOTHING)
            });
        let Primitive::Mesh(mesh) = &mut self.primitives[index].primitive else {
            return;
        };
        let (vertices, indices) = (mesh.vertices.len(), mesh.indices.len());
        tessellator.tessellate_transformed(clip_rect, transform, shape, mesh);
        let mut cover = Rect::NOTHING;
        for vertex in &mesh.vertices[vertices..] {
            cover.extend_with(vertex.pos);
        }
        let cover = cover.intersect(clip_rect);

        // `visual_bounding_rect` is a promise of the shape, the triangles are what is painted.
        if touches(covered, cover, gap) {
            let first = vertices as u32;
            let own = Mesh {
                indices: mesh.indices.drain(indices..).map(|i| i - first).collect(),
                vertices: mesh.vertices.split_off(vertices),
                texture_id: mesh.texture_id,
            };
            self.push(clip_rect, own, cover);
        } else {
            self.covers[index] |= cover;
        }
        // A shape outside of the clip rectangle has no triangles.
        if let Some(ClippedPrimitive {
            primitive: Primitive::Mesh(mesh),
            ..
        }) = self.primitives.last()
            && mesh.is_empty()
        {
            self.primitives.pop();
            self.covers.pop();
        }
    }

    fn push(&mut self, clip_rect: Rect, mesh: Mesh, cover: Rect) {
        self.primitives.push(ClippedPrimitive {
            clip_rect,
            primitive: Primitive::Mesh(mesh),
        });
        self.covers.push(cover);
    }

    /// The mesh `shape` can go into, and what was painted after that mesh.
    fn mesh_for(
        &self,
        clip_rect: Rect,
        transform: TSTransform,
        shape: &Shape,
        gap: f32,
    ) -> Option<(usize, Rect)> {
        let texture_id = shape.texture_id();
        let mut covered = Rect::NOTHING;
        let mut expected = None;
        for (index, of) in self.primitives.iter().enumerate().rev().take(LOOK_BACK) {
            let Primitive::Mesh(mesh) = &of.primitive else {
                return None;
            };
            if mesh.texture_id == texture_id && of.clip_rect == clip_rect {
                return Some((index, covered));
            }
            covered |= self.covers[index];
            let expected = *expected.get_or_insert_with(|| {
                (transform * shape.visual_bounding_rect()).intersect(clip_rect)
            });
            if touches(covered, expected, gap) {
                return None;
            }
        }
        None
    }
}

fn touches(a: Rect, b: Rect, gap: f32) -> bool {
    !a.is_negative() && !b.is_negative() && a.expand(gap).intersects(b)
}
