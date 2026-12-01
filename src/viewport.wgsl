@group(0) @binding(0) var<uniform> camera: mat4x4<f32>;
@group(0) @binding(1) var<storage, read> translations: array<vec4<f32>>;

struct Vertex {
    @builtin(position) position: vec4<f32>,
    @location(0) color: vec4<f32>,
}

@vertex
fn vs_main(
    @location(0) position: vec3<f32>,
    @location(1) color: vec4<f32>,
    @location(2) object: u32,
) -> Vertex {
    var world_position = position;
    if object != 0xffffffffu {
        world_position += translations[object].xyz;
    }
    return Vertex(camera * vec4<f32>(world_position, 1.0), color);
}

@fragment
fn fs_main(vertex: Vertex) -> @location(0) vec4<f32> {
    return vertex.color;
}
