struct Vertex {
    @location(0) texel: vec2f,
    @location(1) position: vec4f,
    @location(2) normal: vec4f,
    @location(3) next_position: vec4f,
    @location(4) next_normal: vec4f,
    @location(5) row_x: vec4f,
    @location(6) row_y: vec4f,
    @location(7) row_z: vec4f,
    @location(8) light: vec3f,
    @location(9) blend: f32,
    @location(10) light_direction: vec3f,
    @location(11) in_hand: f32,
}

struct Fragment {
    @builtin(position) clip: vec4f,
    @location(0) position: vec3f,
    @location(1) texel: vec2f,
    @location(2) light: vec3f,
}

@vertex
fn vertex(v: Vertex) -> Fragment {
    let local = vec4f(mix(v.position.xyz, v.next_position.xyz, v.blend), 1.0);
    let normal = normalize(mix(v.normal.xyz, v.next_normal.xyz, v.blend));
    let position = vec3f(dot(v.row_x, local), dot(v.row_y, local), dot(v.row_z, local));

    // Sides in the shade lose little, or dark rooms would hide everything.
    let facing = dot(normal, v.light_direction);
    let shade = 1.0 + facing * select(13.0 / 44.0, 1.0, facing > 0.0);

    var out: Fragment;
    out.clip = project(position - frame.position);
    if v.in_hand > 0.0 {
        // Closer than anything else, so that it does not stick into walls.
        out.clip.z = 0.7 * out.clip.w + 0.3 * out.clip.z;
    }
    out.position = position;
    out.texel = v.texel;
    out.light = v.light * shade;
    return out;
}

@fragment
fn fragment(in: Fragment) -> @location(0) vec4f {
    let color = sharp_sample(in.texel);
    let lit = color.rgb * mix(in.light, vec3f(1.0), color.a);
    return vec4f(with_fog(lit, in.position), 1.0);
}
