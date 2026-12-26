struct Area {
    // Middle, then half of the width.
    area: vec4f,
}

@group(0) @binding(0) var<uniform> shadows: Area;

struct Vertex {
    @location(1) position: vec4f,
    @location(3) next_position: vec4f,
    @location(5) row_x: vec4f,
    @location(6) row_y: vec4f,
    @location(7) row_z: vec4f,
    @location(9) blend: f32,
}

/// Seen from below, so that the lowest part of a model is the closest.
@vertex
fn vertex(v: Vertex) -> @builtin(position) vec4f {
    let local = vec4f(mix(v.position.xyz, v.next_position.xyz, v.blend), 1.0);
    let position = vec3f(dot(v.row_x, local), dot(v.row_y, local), dot(v.row_z, local));
    let d = (position - shadows.area.xyz) / shadows.area.w;
    return vec4f(d.x, -d.y, d.z * 0.5 + 0.5, 1.0);
}
