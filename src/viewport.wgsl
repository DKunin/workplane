@group(0) @binding(0) var<uniform> camera: mat4x4<f32>;

struct Transform {
    model: mat4x4<f32>,
    normal: mat4x4<f32>,
}

@group(0) @binding(1) var<storage, read> transforms: array<Transform>;

struct Vertex {
    @builtin(position) position: vec4<f32>,
    @location(0) color: vec4<f32>,
}

fn project_vertex(position: vec3<f32>, color: vec4<f32>, object: u32, normal: vec3<f32>) -> Vertex {
    var world_position = vec4<f32>(position, 1.0);
    var shade = 1.0;
    if object != 0xffffffffu {
        world_position = transforms[object].model * world_position;
        if dot(normal, normal) > 0.0 {
            let world_normal = normalize((transforms[object].normal * vec4<f32>(normal, 0.0)).xyz);
            let light = normalize(vec3<f32>(-0.45, -0.5, 1.0));
            shade = 0.62 + 0.38 * max(dot(world_normal, light), 0.0);
        }
    }
    return Vertex(camera * world_position, vec4<f32>(color.rgb * shade, color.a));
}

@vertex
fn vs_main(
    @location(0) position: vec3<f32>,
    @location(1) color: vec4<f32>,
    @location(2) object: u32,
    @location(3) normal: vec3<f32>,
) -> Vertex {
    return project_vertex(position, color, object, normal);
}

@vertex
fn vs_edge(
    @location(0) position: vec3<f32>,
    @location(1) color: vec4<f32>,
    @location(2) object: u32,
    @location(3) normal: vec3<f32>,
) -> Vertex {
    var vertex = project_vertex(position, color, object, normal);
    // Keep the stroke just ahead of its own face to avoid depth flicker.
    vertex.position.z -= max(0.00007, vertex.position.w * 0.00000035);
    return vertex;
}

@fragment
fn fs_main(vertex: Vertex) -> @location(0) vec4<f32> {
    return vertex.color;
}
