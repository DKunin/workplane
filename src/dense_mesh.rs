use std::sync::Arc;

use glam::{DMat3, DVec3};

use crate::model::Mesh;

pub const DENSE_TRIANGLES: usize = 150_000;
const PREVIEW_TRIANGLES: usize = 75_000;
const PICK_CHUNK_SIZE: usize = 96;

pub struct DenseMesh {
    pub source: Arc<Mesh>,
    chunks: Vec<Bounds>,
}

#[derive(Clone, Copy)]
struct Bounds {
    min: DVec3,
    max: DVec3,
}

impl Bounds {
    fn empty() -> Self {
        Self {
            min: DVec3::splat(f64::INFINITY),
            max: DVec3::splat(f64::NEG_INFINITY),
        }
    }

    fn include(&mut self, vertex: DVec3) {
        self.min = self.min.min(vertex);
        self.max = self.max.max(vertex);
    }

    fn intersects(&self, origin: DVec3, direction: DVec3, limit: f64) -> bool {
        let mut near: f64 = 0.;
        let mut far = limit;
        for axis in 0..3 {
            if direction[axis] == 0. {
                if !(self.min[axis]..=self.max[axis]).contains(&origin[axis]) {
                    return false;
                }
            } else {
                let a = (self.min[axis] - origin[axis]) / direction[axis];
                let b = (self.max[axis] - origin[axis]) / direction[axis];
                near = near.max(a.min(b));
                far = far.min(a.max(b));
                if near > far {
                    return false;
                }
            }
        }
        true
    }
}

pub fn point(vertex: [f32; 3]) -> DVec3 {
    DVec3::from_array(vertex.map(f64::from))
}

impl DenseMesh {
    pub fn new(source: Arc<Mesh>) -> (Self, Vec<u32>) {
        let indices: Vec<_> = source
            .faces
            .iter()
            .flatten()
            .map(|&index| index as u32)
            .collect();
        let adapter =
            meshopt::VertexDataAdapter::new(bytemuck::cast_slice(&source.vertices), 12, 0)
                .expect("vertices contain packed XYZ coordinates");
        let target = (PREVIEW_TRIANGLES * 3).min(indices.len());
        let mut preview = meshopt::simplify(
            &indices,
            &adapter,
            target,
            0.002,
            meshopt::SimplifyOptions::empty(),
            None,
        );
        if preview.len() > DENSE_TRIANGLES * 3 {
            let coarse = meshopt::simplify_sloppy(&indices, &adapter, target, 0.01, None);
            if !coarse.is_empty() {
                preview = coarse;
            }
        }
        if preview.is_empty() {
            preview = indices;
        }
        let chunks = source
            .faces
            .chunks(PICK_CHUNK_SIZE)
            .map(|faces| {
                let mut bounds = Bounds::empty();
                for &index in faces.iter().flatten() {
                    bounds.include(point(source.vertices[index]));
                }
                bounds
            })
            .collect();
        (Self { source, chunks }, preview)
    }

    pub fn bounds(&self, basis: DMat3) -> (DVec3, DVec3) {
        let mut bounds = Bounds::empty();
        for &vertex in &self.source.vertices {
            bounds.include(basis * point(vertex));
        }
        (bounds.min, bounds.max)
    }

    pub fn pick(
        &self,
        origin: DVec3,
        direction: DVec3,
        nearest: f64,
    ) -> Option<(f64, DVec3, DVec3)> {
        let mut best = nearest;
        let mut hit = None;
        for (bounds, faces) in self
            .chunks
            .iter()
            .zip(self.source.faces.chunks(PICK_CHUNK_SIZE))
        {
            if !bounds.intersects(origin, direction, best) {
                continue;
            }
            for face in faces {
                let triangle = face.map(|index| point(self.source.vertices[index]));
                if let Some((t, point, normal)) = triangle_hit(triangle, origin, direction, best) {
                    best = t;
                    hit = Some((t, point, normal));
                }
            }
        }
        hit
    }
}

pub fn triangle_hit(
    [a, b, c]: [DVec3; 3],
    origin: DVec3,
    direction: DVec3,
    nearest: f64,
) -> Option<(f64, DVec3, DVec3)> {
    let edge = b - a;
    let other = c - a;
    let p = direction.cross(other);
    let determinant = edge.dot(p);
    if determinant.abs() <= 1e-14 {
        return None;
    }
    let delta = origin - a;
    let u = delta.dot(p) / determinant;
    let q = delta.cross(edge);
    let v = direction.dot(q) / determinant;
    let t = other.dot(q) / determinant;
    (u >= 0. && v >= 0. && u + v <= 1. && t >= 0. && t < nearest)
        .then(|| (t, a + u * edge + v * other, edge.cross(other)))
}
