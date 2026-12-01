use std::{cell::Cell, sync::Arc};

use bytemuck::{Pod, Zeroable};
use eframe::{
    egui,
    egui_wgpu::{self, wgpu},
};
use glam::{DMat3, DVec2, DVec3, Mat4, Vec3, Vec4};
use wgpu::util::DeviceExt;

use crate::model::Footprint;

#[derive(Clone, Copy, Pod, Zeroable)]
#[repr(C)]
pub struct Vertex {
    position: [f32; 3],
    color: [f32; 4],
    object: u32,
}

impl Vertex {
    fn new(position: Vec3, color: [f32; 4], object: u32) -> Self {
        Self {
            position: position.to_array(),
            color,
            object,
        }
    }
}

#[derive(Clone, Copy)]
struct PlaneBounds {
    basis: DMat3,
    min: DVec3,
    max: DVec3,
}

pub struct DisplayMesh {
    pub index: usize,
    pub facets: Vec<[DVec3; 3]>,
    bounds_min: DVec3,
    pub dimensions: DVec3,
    evaluated_at: DVec3,
    pub position: DVec3,
    plane_bounds: Cell<Option<PlaneBounds>>,
}

impl DisplayMesh {
    pub fn new(
        index: usize,
        facets: Vec<[DVec3; 3]>,
        min: DVec3,
        max: DVec3,
        position: DVec3,
    ) -> Self {
        Self {
            index,
            facets,
            bounds_min: min,
            dimensions: max - min,
            evaluated_at: position,
            position,
            plane_bounds: Cell::new(None),
        }
    }

    pub fn translation(&self) -> DVec3 {
        self.position - self.evaluated_at
    }

    pub fn bounds_min(&self) -> DVec3 {
        self.bounds_min + self.translation()
    }

    pub fn min(&self) -> Vec3 {
        self.bounds_min().as_vec3()
    }

    pub fn max(&self) -> Vec3 {
        (self.bounds_min() + self.dimensions).as_vec3()
    }

    pub fn footprint(&self, plane: Workplane) -> Footprint {
        if plane.basis == DMat3::IDENTITY {
            return Footprint {
                min: self.bounds_min(),
                span: self.dimensions.truncate(),
                height: self.dimensions.z,
                basis: plane.basis,
            };
        }
        let bounds = self
            .plane_bounds
            .get()
            .filter(|bounds| bounds.basis == plane.basis)
            .unwrap_or_else(|| {
                let to_local = plane.basis.transpose();
                let mut min = DVec3::splat(f64::INFINITY);
                let mut max = DVec3::splat(f64::NEG_INFINITY);
                for &vertex in self.facets.iter().flatten() {
                    let point = to_local * (vertex - self.bounds_min);
                    min = min.min(point);
                    max = max.max(point);
                }
                let bounds = PlaneBounds {
                    basis: plane.basis,
                    min,
                    max,
                };
                self.plane_bounds.set(Some(bounds));
                bounds
            });
        let dimensions = bounds.max - bounds.min;
        Footprint {
            min: self.bounds_min() + plane.basis * bounds.min,
            span: dimensions.truncate(),
            height: dimensions.z,
            basis: plane.basis,
        }
    }

    pub fn clearance(&self, plane: Workplane) -> f64 {
        plane.signed_distance(self.footprint(plane).min)
    }
}

#[derive(Clone, Copy, PartialEq)]
pub struct Workplane {
    pub origin: DVec3,
    pub basis: DMat3,
}

impl Default for Workplane {
    fn default() -> Self {
        Self {
            origin: DVec3::ZERO,
            basis: DMat3::IDENTITY,
        }
    }
}

impl Workplane {
    pub fn from_face(origin: DVec3, normal: DVec3) -> Self {
        let reference = if normal.x.abs() > 0.9 {
            DVec3::Y
        } else {
            DVec3::X
        };
        let u = (reference - normal * reference.dot(normal)).normalize();
        Self {
            origin,
            basis: DMat3::from_cols(u, normal.cross(u), normal),
        }
    }

    pub fn normal(self) -> DVec3 {
        self.basis.z_axis
    }

    pub fn signed_distance(self, point: DVec3) -> f64 {
        (point - self.origin).dot(self.normal())
    }

    pub fn coordinates(self, point: DVec3) -> DVec2 {
        (self.basis.transpose() * (point - self.origin)).truncate()
    }

    pub fn point(self, coordinates: DVec2) -> DVec3 {
        self.origin + self.vector(coordinates)
    }

    pub fn vector(self, coordinates: DVec2) -> DVec3 {
        self.basis * coordinates.extend(0.)
    }

    pub fn intersect(self, (origin, direction): (Vec3, Vec3)) -> Option<DVec2> {
        let origin = origin.as_dvec3();
        let direction = direction.as_dvec3();
        let cosine = direction.dot(self.normal());
        if cosine.abs() < 1e-8 {
            return None;
        }
        let t = -self.signed_distance(origin) / cosine;
        (0.0..2e6)
            .contains(&t)
            .then(|| self.coordinates(origin + direction * t))
    }
}

pub type Meshes = Vec<DisplayMesh>;

#[derive(Default)]
pub struct RenderGeometry {
    vertices: Vec<Vertex>,
    solid_count: u32,
}

pub fn vertices(meshes: &Meshes, color: impl Fn(usize) -> [f32; 4]) -> Arc<RenderGeometry> {
    let light = Vec3::new(-0.45, -0.5, 1.).normalize();
    let mut geometry = RenderGeometry::default();
    for translucent in [false, true] {
        for mesh in meshes {
            let base = color(mesh.index);
            if (base[3] < 1.) != translucent {
                continue;
            }
            for &[a, b, c] in &mesh.facets {
                let normal = (b - a).cross(c - a).normalize_or_zero().as_vec3();
                let shade = 0.62 + 0.38 * normal.dot(light).max(0.);
                let color = [base[0] * shade, base[1] * shade, base[2] * shade, base[3]];
                geometry.vertices.extend(
                    [a, b, c].map(|point| Vertex::new(point.as_vec3(), color, mesh.index as u32)),
                );
            }
        }
        if !translucent {
            geometry.solid_count = geometry.vertices.len() as u32;
        }
    }
    Arc::new(geometry)
}

pub struct Camera {
    pub target: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    pub distance: f32,
}

impl Default for Camera {
    fn default() -> Self {
        Self {
            target: Vec3::new(0., 0., 4.),
            yaw: -0.91,
            pitch: 0.62,
            distance: 130.,
        }
    }
}

const VERTICAL_FOV: f32 = 0.66;

impl Camera {
    fn back(&self) -> Vec3 {
        Vec3::new(
            self.yaw.cos() * self.pitch.cos(),
            self.yaw.sin() * self.pitch.cos(),
            self.pitch.sin(),
        )
    }

    pub fn orbit(&mut self, delta: egui::Vec2) {
        self.yaw -= delta.x * 0.008;
        self.pitch = (self.pitch + delta.y * 0.008).clamp(-1.565, 1.565);
    }

    pub fn units_per_point(&self, viewport_height: f32) -> f32 {
        2. * self.distance * (VERTICAL_FOV / 2.).tan() / viewport_height.max(1.)
    }

    pub fn pan(&mut self, delta: egui::Vec2, viewport_height: f32) {
        let back = self.back();
        let right = Vec3::Z.cross(back).normalize();
        let up = back.cross(right);
        self.target += (-right * delta.x + up * delta.y) * self.units_per_point(viewport_height);
    }

    pub fn matrix(&self, rect: egui::Rect) -> Mat4 {
        let eye = self.target + self.distance * self.back();
        Mat4::perspective_rh(
            VERTICAL_FOV,
            rect.width() / rect.height().max(1.),
            0.1,
            self.distance.max(100.) * 10.,
        ) * Mat4::look_at_rh(eye, self.target, Vec3::Z)
    }

    pub fn fit(&mut self, meshes: &Meshes, rect: egui::Rect) {
        let bounds = meshes
            .iter()
            .map(|mesh| (mesh.min(), mesh.max()))
            .reduce(|(lo, hi), (min, max)| (lo.min(min), hi.max(max)));
        if let Some((min, max)) = bounds {
            self.target = (min + max) / 2.;
            self.distance = ((max - min).length() * 1.85
                / (rect.width() / rect.height().max(1.)).min(1.))
            .clamp(8., 1e6);
        }
    }
}

pub fn project(matrix: Mat4, rect: egui::Rect, point: Vec3) -> Option<egui::Pos2> {
    let p = matrix * point.extend(1.);
    (p.w > 0.).then(|| {
        rect.center()
            + egui::vec2(
                p.x / p.w * rect.width() / 2.,
                -p.y / p.w * rect.height() / 2.,
            )
    })
}

pub fn ray(matrix: Mat4, rect: egui::Rect, pointer: egui::Pos2) -> (Vec3, Vec3) {
    let xy = (pointer - rect.center()) * 2.;
    let inverse = matrix.inverse();
    let near = inverse * Vec4::new(xy.x / rect.width(), -xy.y / rect.height(), 0., 1.);
    let far = inverse * Vec4::new(xy.x / rect.width(), -xy.y / rect.height(), 0.9, 1.);
    (
        near.truncate() / near.w,
        (far.truncate() / far.w - near.truncate() / near.w).normalize(),
    )
}

pub fn plane((origin, direction): (Vec3, Vec3), z: f32) -> Option<Vec3> {
    let t = (z - origin.z) / direction.z;
    (0.0..2e6).contains(&t).then(|| origin + direction * t)
}

pub fn snap_vertex_on_plane(
    meshes: &Meshes,
    matrix: Mat4,
    rect: egui::Rect,
    pointer: egui::Pos2,
    plane: Workplane,
) -> Option<DVec3> {
    let mut distance = 10_f32.powi(2);
    let mut snapped = None;
    for mesh in meshes {
        let translation = mesh.translation();
        for &vertex in mesh.facets.iter().flatten() {
            let vertex = vertex + translation;
            if plane.signed_distance(vertex).abs() <= 1e-8
                && let Some(projected) = project(matrix, rect, vertex.as_vec3())
            {
                let distance_sq = (pointer - projected).length_sq();
                if distance_sq < distance {
                    distance = distance_sq;
                    snapped = Some(vertex);
                }
            }
        }
    }
    snapped
}

pub struct SurfaceHit {
    pub index: usize,
    pub plane: Workplane,
}

pub fn pick(meshes: &Meshes, ray: (Vec3, Vec3)) -> Option<usize> {
    pick_surface(meshes, ray).map(|hit| hit.index)
}

pub fn pick_surface(meshes: &Meshes, (origin, direction): (Vec3, Vec3)) -> Option<SurfaceHit> {
    let origin = origin.as_dvec3();
    let direction = direction.as_dvec3();
    let mut nearest = f64::INFINITY;
    let mut hit = None;
    for mesh in meshes {
        let translation = mesh.translation();
        let origin = origin - translation;
        for &[a, b, c] in &mesh.facets {
            let edge = b - a;
            let other = c - a;
            let p = direction.cross(other);
            let determinant = edge.dot(p);
            if determinant.abs() < 1e-7 {
                continue;
            }
            let delta = origin - a;
            let u = delta.dot(p) / determinant;
            let q = delta.cross(edge);
            let v = direction.dot(q) / determinant;
            let t = other.dot(q) / determinant;
            if u >= 0. && v >= 0. && u + v <= 1. && t >= 0. && t < nearest {
                nearest = t;
                let point = a + edge * u + other * v + translation;
                let normal = edge.cross(other).normalize();
                hit = Some(SurfaceHit {
                    index: mesh.index,
                    plane: Workplane::from_face(point, normal),
                });
            }
        }
    }
    hit
}

pub struct Viewport {
    pub matrix: Mat4,
    pub workplane: Option<Workplane>,
    pub geometry: Arc<RenderGeometry>,
    pub translations: Arc<Vec<[f32; 4]>>,
}

struct Gpu {
    grid: wgpu::Buffer,
    workplane: Option<Workplane>,
    grid_count: u32,
    mesh: Option<(Arc<RenderGeometry>, wgpu::Buffer)>,
    faces: wgpu::RenderPipeline,
    hole_back: wgpu::RenderPipeline,
    hole_front: wgpu::RenderPipeline,
    lines: wgpu::RenderPipeline,
    camera: wgpu::Buffer,
    translations: wgpu::Buffer,
    previous_translations: Option<Arc<Vec<[f32; 4]>>>,
    layout: wgpu::BindGroupLayout,
    bind: wgpu::BindGroup,
}

fn translation_buffer(device: &wgpu::Device, entries: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("Workplane object translations"),
        size: (entries.max(1).next_power_of_two() * size_of::<[f32; 4]>()) as u64,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

fn bind_viewport(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    camera: &wgpu::Buffer,
    translations: &wgpu::Buffer,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: camera.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: translations.as_entire_binding(),
            },
        ],
    })
}

pub fn initialize(state: &egui_wgpu::RenderState) {
    let device = &state.device;
    let shader = device.create_shader_module(wgpu::include_wgsl!("viewport.wgsl"));
    let camera = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("Workplane camera"),
        size: 64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let translations = translation_buffer(device, 1);
    let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::VERTEX,
        ty: wgpu::BindingType::Buffer {
            ty,
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    };
    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: None,
        entries: &[
            entry(0, wgpu::BufferBindingType::Uniform),
            entry(1, wgpu::BufferBindingType::Storage { read_only: true }),
        ],
    });
    let bind = bind_viewport(device, &layout, &camera, &translations);
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: None,
        bind_group_layouts: &[&layout],
        push_constant_ranges: &[],
    });
    let pipeline = |topology, cull_mode, transparent: bool| {
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("Workplane viewport"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<Vertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x4, 2 => Uint32],
                }],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: state.target_format,
                    blend: transparent.then_some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState {
                topology,
                cull_mode,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth32Float,
                depth_write_enabled: !transparent,
                depth_compare: wgpu::CompareFunction::LessEqual,
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        })
    };
    let grid = grid_vertices(None);
    let grid_count = grid.len() as u32;
    state.renderer.write().callback_resources.insert(Gpu {
        grid: buffer(device, &grid),
        workplane: None,
        grid_count,
        mesh: None,
        faces: pipeline(wgpu::PrimitiveTopology::TriangleList, None, false),
        hole_back: pipeline(
            wgpu::PrimitiveTopology::TriangleList,
            Some(wgpu::Face::Front),
            true,
        ),
        hole_front: pipeline(
            wgpu::PrimitiveTopology::TriangleList,
            Some(wgpu::Face::Back),
            true,
        ),
        lines: pipeline(wgpu::PrimitiveTopology::LineList, None, false),
        camera,
        translations,
        previous_translations: None,
        layout,
        bind,
    });
}

fn grid_vertices(workplane: Option<Workplane>) -> Vec<Vertex> {
    let plane = workplane.unwrap_or_default();
    let mut grid = Vec::new();
    for i in -100..=100 {
        let p = f64::from(i) * 2.;
        let c = if i == 0 {
            [0.27, 0.45, 0.54, 1.]
        } else if i % 5 == 0 {
            [0.22, 0.32, 0.39, 1.]
        } else {
            [0.16, 0.23, 0.29, 1.]
        };
        for point in [
            [p, -200., -0.006],
            [p, 200., -0.006],
            [-200., p, -0.006],
            [200., p, -0.006],
        ] {
            let color = if workplane.is_some() {
                [c[0] * 1.8, c[1] * 0.94, c[2] * 0.51, 1.]
            } else {
                c
            };
            grid.push(Vertex::new(
                (plane.origin + plane.basis * DVec3::from_array(point)).as_vec3(),
                color,
                u32::MAX,
            ));
        }
    }
    grid
}

fn buffer(device: &wgpu::Device, vertices: &[Vertex]) -> wgpu::Buffer {
    device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("Workplane vertices"),
        contents: bytemuck::cast_slice(vertices),
        usage: wgpu::BufferUsages::VERTEX,
    })
}

impl egui_wgpu::CallbackTrait for Viewport {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        _: &egui_wgpu::ScreenDescriptor,
        _: &mut wgpu::CommandEncoder,
        resources: &mut egui_wgpu::CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        let gpu: &mut Gpu = resources.get_mut().unwrap();
        queue.write_buffer(
            &gpu.camera,
            0,
            bytemuck::cast_slice(&self.matrix.to_cols_array()),
        );
        if gpu.workplane != self.workplane {
            let grid = grid_vertices(self.workplane);
            gpu.grid = buffer(device, &grid);
            gpu.workplane = self.workplane;
        }
        if self.geometry.vertices.is_empty() {
            gpu.mesh = None;
        } else if gpu
            .mesh
            .as_ref()
            .is_none_or(|(last, _)| !Arc::ptr_eq(last, &self.geometry))
        {
            gpu.mesh = Some((
                Arc::clone(&self.geometry),
                buffer(device, &self.geometry.vertices),
            ));
        }
        if gpu
            .previous_translations
            .as_ref()
            .is_none_or(|last| !Arc::ptr_eq(last, &self.translations))
        {
            let data = bytemuck::cast_slice(&self.translations);
            if data.len() as u64 > gpu.translations.size() {
                gpu.translations = translation_buffer(device, self.translations.len());
                gpu.bind = bind_viewport(device, &gpu.layout, &gpu.camera, &gpu.translations);
            }
            if !data.is_empty() {
                queue.write_buffer(&gpu.translations, 0, data);
            }
            gpu.previous_translations = Some(Arc::clone(&self.translations));
        }
        Vec::new()
    }

    fn paint(
        &self,
        _: egui::PaintCallbackInfo,
        pass: &mut wgpu::RenderPass<'static>,
        resources: &egui_wgpu::CallbackResources,
    ) {
        let gpu: &Gpu = resources.get().unwrap();
        pass.set_pipeline(&gpu.lines);
        pass.set_bind_group(0, &gpu.bind, &[]);
        pass.set_vertex_buffer(0, gpu.grid.slice(..));
        pass.draw(0..gpu.grid_count, 0..1);
        if let Some((geometry, buffer)) = &gpu.mesh {
            pass.set_vertex_buffer(0, buffer.slice(..));
            let solid_end = geometry.solid_count;
            let end = geometry.vertices.len() as u32;
            if solid_end > 0 {
                pass.set_pipeline(&gpu.faces);
                pass.draw(0..solid_end, 0..1);
            }
            if solid_end < end {
                // Both sides remain visible, while the opaque depth buffer still hides occluded cutters.
                for pipeline in [&gpu.hole_back, &gpu.hole_front] {
                    pass.set_pipeline(pipeline);
                    pass.draw(solid_end..end, 0..1);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn orbit_crosses_the_workplane_and_stops_before_both_poles() {
        let mut camera = Camera::default();
        camera.orbit(egui::vec2(0., -160.));
        assert!(camera.pitch < 0.);
        assert!((camera.target + camera.back() * camera.distance).z < 0.);
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(850., 600.));
        assert!(ray(camera.matrix(rect), rect, rect.center()).1.z > 0.);
        for (delta, expected) in [(1000., 1.565), (-1000., -1.565)] {
            camera.orbit(egui::vec2(0., delta));
            assert_eq!(camera.pitch, expected);
            assert!(camera.matrix(rect).is_finite());
        }
    }

    #[test]
    fn pan_tracks_pointer_in_screen_space_at_any_camera_angle() {
        let rect = egui::Rect::from_min_size(egui::pos2(30., 50.), egui::vec2(850., 550.));
        let delta = egui::vec2(88., -64.);
        for (yaw, pitch, distance) in [(-0.91, 0.62, 130.), (1.2, 1.565, 300.), (0., 0.04, 25.)] {
            let mut camera = Camera {
                yaw,
                pitch,
                distance,
                ..Camera::default()
            };
            let world_point = camera.target;
            let before = project(camera.matrix(rect), rect, world_point).unwrap();
            camera.pan(delta, rect.height());
            let after = project(camera.matrix(rect), rect, world_point).unwrap();
            assert!((after - before - delta).length() < 0.01);
            assert_eq!(
                (camera.yaw, camera.pitch, camera.distance),
                (yaw, pitch, distance)
            );
        }
    }
}
