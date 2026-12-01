use std::sync::Arc;

use bytemuck::{Pod, Zeroable};
use eframe::{
    egui,
    egui_wgpu::{self, wgpu},
};
use glam::{Mat4, Vec3, Vec4};
use wgpu::util::DeviceExt;

#[derive(Clone, Copy, Pod, Zeroable)]
#[repr(C)]
pub struct Vertex {
    position: [f32; 3],
    color: [f32; 4],
}

impl Vertex {
    fn new(position: Vec3, color: [f32; 4]) -> Self {
        Self {
            position: position.to_array(),
            color,
        }
    }
}

pub struct DisplayMesh {
    pub index: usize,
    pub facets: Vec<[Vec3; 3]>,
    pub min: Vec3,
    pub max: Vec3,
}

pub type Meshes = Vec<DisplayMesh>;

pub fn vertices(meshes: &Meshes, color: impl Fn(usize) -> [f32; 4]) -> Arc<Vec<Vertex>> {
    let light = Vec3::new(-0.45, -0.5, 1.).normalize();
    Arc::new(
        meshes
            .iter()
            .flat_map(|mesh| {
                let base = color(mesh.index);
                mesh.facets.iter().flat_map(move |&[a, b, c]| {
                    let normal = (b - a).cross(c - a).normalize_or_zero();
                    let shade = 0.62 + 0.38 * normal.dot(light).max(0.);
                    let color = [base[0] * shade, base[1] * shade, base[2] * shade, base[3]];
                    [
                        Vertex::new(a, color),
                        Vertex::new(b, color),
                        Vertex::new(c, color),
                    ]
                })
            })
            .collect(),
    )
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

impl Camera {
    pub fn matrix(&self, rect: egui::Rect) -> Mat4 {
        let eye = self.target
            + self.distance
                * Vec3::new(
                    self.yaw.cos() * self.pitch.cos(),
                    self.yaw.sin() * self.pitch.cos(),
                    self.pitch.sin(),
                );
        Mat4::perspective_rh(
            0.66,
            rect.width() / rect.height().max(1.),
            0.1,
            self.distance.max(100.) * 10.,
        ) * Mat4::look_at_rh(eye, self.target, Vec3::Z)
    }

    pub fn fit(&mut self, meshes: &Meshes, rect: egui::Rect) {
        let bounds = meshes
            .iter()
            .map(|mesh| (mesh.min, mesh.max))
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

pub fn pick(meshes: &Meshes, (origin, direction): (Vec3, Vec3)) -> Option<usize> {
    let mut nearest = f32::INFINITY;
    let mut hit = None;
    for mesh in meshes {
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
                hit = Some(mesh.index);
            }
        }
    }
    hit
}

pub struct Viewport {
    pub matrix: Mat4,
    pub vertices: Arc<Vec<Vertex>>,
}

struct Gpu {
    grid: wgpu::Buffer,
    grid_count: u32,
    mesh: Option<(Arc<Vec<Vertex>>, wgpu::Buffer)>,
    faces: wgpu::RenderPipeline,
    lines: wgpu::RenderPipeline,
    camera: wgpu::Buffer,
    bind: wgpu::BindGroup,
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
    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: None,
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::VERTEX,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        }],
    });
    let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &layout,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: camera.as_entire_binding(),
        }],
    });
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: None,
        bind_group_layouts: &[&layout],
        push_constant_ranges: &[],
    });
    let pipeline = |topology| {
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
                    attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x4],
                }],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(state.target_format.into())],
            }),
            primitive: wgpu::PrimitiveState {
                topology,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth32Float,
                depth_write_enabled: true,
                depth_compare: wgpu::CompareFunction::LessEqual,
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        })
    };
    let mut grid = Vec::new();
    for i in -100..=100 {
        let p = i as f32 * 2.;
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
            grid.push(Vertex::new(Vec3::from_array(point), c));
        }
    }
    let grid_count = grid.len() as u32;
    state.renderer.write().callback_resources.insert(Gpu {
        grid: buffer(device, &grid),
        grid_count,
        mesh: None,
        faces: pipeline(wgpu::PrimitiveTopology::TriangleList),
        lines: pipeline(wgpu::PrimitiveTopology::LineList),
        camera,
        bind,
    });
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
        if self.vertices.is_empty() {
            gpu.mesh = None;
        } else if gpu
            .mesh
            .as_ref()
            .is_none_or(|(last, _)| !Arc::ptr_eq(last, &self.vertices))
        {
            gpu.mesh = Some((Arc::clone(&self.vertices), buffer(device, &self.vertices)));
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
        if let Some((vertices, buffer)) = &gpu.mesh {
            pass.set_pipeline(&gpu.faces);
            pass.set_vertex_buffer(0, buffer.slice(..));
            pass.draw(0..vertices.len() as u32, 0..1);
        }
    }
}
