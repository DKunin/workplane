@group(0) @binding(0) var<uniform> camera: mat4x4<f32>;

struct Vertex {
    @builtin(position) position: vec4<f32>,
    @location(0) color: vec4<f32>,
}

@vertex
fn vs_main(@location(0) position: vec3<f32>, @location(1) color: vec4<f32>) -> Vertex {
    return Vertex(camera * vec4<f32>(position, 1.0), color);
}

@fragment
fn fs_main(vertex: Vertex) -> @location(0) vec4<f32> {
    let pixel = vec2<u32>(vertex.position.xy);
    if vertex.color.a < 1.0 && (pixel.x + pixel.y) % 4u != 0u {
        discard;
    }
    return vec4<f32>(vertex.color.rgb, 1.0);
}
