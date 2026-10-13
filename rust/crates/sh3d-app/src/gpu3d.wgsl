struct Camera {
    world_to_view: mat4x4<f32>,
    camera_world: vec4<f32>,
    ambient: vec4<f32>,
    projection: vec4<f32>,
    projection_offset: vec4<f32>,
    atlas_size: vec4<f32>,
    counts: vec4<u32>,
};

struct DirectionalLight {
    color: vec4<f32>,
    direction: vec4<f32>,
};

struct PointLight {
    color: vec4<f32>,
    position: vec4<f32>,
    attenuation: vec4<f32>,
    scope_min: vec4<f32>,
    scope_max: vec4<f32>,
};

struct ObjectTransform {
    placement: mat4x4<f32>,
    normals: mat4x4<f32>,
    flags: vec4<f32>,
};

@group(0) @binding(0) var<uniform> camera: Camera;
@group(0) @binding(1) var atlas_texture: texture_2d_array<f32>;
@group(0) @binding(2) var atlas_sampler: sampler;
@group(0) @binding(3) var<storage, read> directional_lights: array<DirectionalLight>;
@group(0) @binding(4) var<storage, read> point_lights: array<PointLight>;
@group(0) @binding(5) var<storage, read> object_transforms: array<ObjectTransform>;

struct VertexInput {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) texture_coordinate: vec2<f32>,
    @location(3) vertex_color: vec4<f32>,
    @location(4) base_color: vec4<f32>,
    @location(5) ambient_shininess: vec4<f32>,
    @location(6) specular_cull: vec4<f32>,
    @location(7) texture_rect: vec4<f32>,
    @location(8) barycentric: vec3<f32>,
    @location(9) flags: vec4<f32>,
    @location(10) object_index: u32,
    @location(11) texture_layer: u32,
};

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) world_position: vec3<f32>,
    @location(1) normal_world: vec3<f32>,
    @location(2) texture_coordinate: vec2<f32>,
    @location(3) vertex_color: vec4<f32>,
    @location(4) base_color: vec4<f32>,
    @location(5) ambient_shininess: vec4<f32>,
    @location(6) specular_cull: vec4<f32>,
    @location(7) texture_rect: vec4<f32>,
    @location(8) barycentric: vec3<f32>,
    @location(9) flags: vec4<f32>,
    @location(10) @interpolate(flat) texture_layer: u32,
};

@vertex
fn vs_main(input: VertexInput) -> VertexOutput {
    var output: VertexOutput;
    var world_position = input.position;
    var normal_world = input.normal;
    var specular_cull = input.specular_cull;
    if input.object_index != 0u {
        let transform = object_transforms[input.object_index];
        world_position = (transform.placement * vec4<f32>(world_position, 1.0)).xyz;
        normal_world = normalize((transform.normals * vec4<f32>(normal_world, 0.0)).xyz);
        if transform.flags.x > 0.5 && specular_cull.w != 0.0 {
            specular_cull.w = 3.0 - specular_cull.w;
        }
    }
    var view_position: vec3<f32>;
    if input.flags.y > 0.5 {
        view_position = normalize((camera.world_to_view * vec4<f32>(input.position, 0.0)).xyz)
            * camera.projection.w * 0.999;
    } else {
        view_position = (camera.world_to_view * vec4<f32>(world_position, 1.0)).xyz;
    }
    let near_clip = camera.projection.z;
    let far_clip = camera.projection.w;
    let depth_a = far_clip / (near_clip - far_clip);
    let depth_b = far_clip * near_clip / (near_clip - far_clip);
    output.clip_position = vec4<f32>(
        view_position.x / camera.projection.x + camera.projection_offset.x * view_position.z,
        view_position.y * camera.projection.y / camera.projection.x + camera.projection_offset.y * view_position.z,
        depth_a * view_position.z + depth_b,
        -view_position.z,
    );
    output.world_position = world_position;
    output.normal_world = normal_world;
    output.texture_coordinate = input.texture_coordinate;
    output.vertex_color = input.vertex_color;
    output.base_color = input.base_color;
    output.ambient_shininess = input.ambient_shininess;
    output.specular_cull = specular_cull;
    output.texture_rect = input.texture_rect;
    output.texture_layer = input.texture_layer;
    output.barycentric = input.barycentric;
    output.flags = input.flags;
    if input.object_index != 0u && object_transforms[input.object_index].flags.y > 0.5 {
        output.clip_position = vec4<f32>(2.0, 2.0, 2.0, 1.0);
    }
    return output;
}

fn point_in_scope(light: PointLight, position: vec3<f32>) -> bool {
    if light.scope_min.w < 0.5 {
        let offset = position - light.scope_min.xyz;
        return dot(offset, offset) <= light.scope_max.w * light.scope_max.w;
    }
    return all(position >= light.scope_min.xyz) && all(position <= light.scope_max.xyz);
}

fn texture_color(input: VertexOutput) -> vec4<f32> {
    if input.flags.x < 0.5 {
        return vec4<f32>(1.0);
    }
    let wrapped = fract(input.texture_coordinate);
    let atlas_coordinate = vec2<f32>(
        input.texture_rect.x + wrapped.x * input.texture_rect.z,
        input.texture_rect.y + (1.0 - wrapped.y) * input.texture_rect.w,
    ) / camera.atlas_size.xy;
    var sampled = textureSample(atlas_texture, atlas_sampler, atlas_coordinate, i32(input.texture_layer));
    // Match the CPU classification of one-step alpha quantization noise.
    if sampled.a >= 254.0 / 255.0 { sampled.a = 1.0; }
    return sampled;
}

@fragment
fn fs_main(input: VertexOutput, @builtin(front_facing) front_facing: bool) -> @location(0) vec4<f32> {
    let cull_face = u32(input.specular_cull.w + 0.5);
    let drawing_mode = camera.counts.z;
    let edge_distance = min(input.barycentric.x, min(input.barycentric.y, input.barycentric.z));
    let edge_width = max(fwidth(edge_distance), 0.000001);
    let wire = 1.0 - smoothstep(0.0, edge_width, edge_distance);
    let culled = (cull_face == 1u && !front_facing) || (cull_face == 2u && front_facing);
    if culled {
        if input.flags.y > 0.5 || input.flags.w > 0.5 || drawing_mode == 0u || wire <= 0.0 {
            discard;
        }
    }

    let diffuse = input.base_color.rgb * input.vertex_color.rgb;
    var rgb = diffuse;
    if input.flags.z > 0.5 {
        let normal = normalize(input.normal_world);
        let view_direction = normalize(camera.camera_world.xyz - input.world_position);
        rgb = input.ambient_shininess.rgb * camera.ambient.rgb;
        for (var index = 0u; index < camera.counts.x; index += 1u) {
            let light = directional_lights[index];
            let light_direction = normalize(light.direction.xyz);
            let normal_dot_light = max(dot(normal, light_direction), 0.0);
            if normal_dot_light > 0.0 {
                rgb += diffuse * light.color.rgb * normal_dot_light;
                let halfway = normalize(light_direction + view_direction);
                rgb += input.specular_cull.rgb * light.color.rgb
                    * pow(max(dot(normal, halfway), 0.0), max(input.ambient_shininess.w, 1.0));
            }
        }
        for (var index = 0u; index < camera.counts.y; index += 1u) {
            let light = point_lights[index];
            if point_in_scope(light, input.world_position) {
                let offset = light.position.xyz - input.world_position;
                let distance = length(offset);
                if distance > 0.000001 {
                    let light_direction = offset / distance;
                    let normal_dot_light = max(dot(normal, light_direction), 0.0);
                    let divisor = light.attenuation.x
                        + light.attenuation.y * distance
                        + light.attenuation.z * distance * distance;
                    if normal_dot_light > 0.0 && divisor > 0.0 {
                        let radiance = light.color.rgb / divisor;
                        rgb += diffuse * radiance * normal_dot_light;
                        let halfway = normalize(light_direction + view_direction);
                        rgb += input.specular_cull.rgb * radiance
                            * pow(max(dot(normal, halfway), 0.0), max(input.ambient_shininess.w, 1.0));
                    }
                }
            }
        }
        rgb = clamp(rgb, vec3<f32>(0.0), vec3<f32>(1.0));
    }

    var color = vec4<f32>(rgb, input.base_color.a * input.vertex_color.a)
        * texture_color(input);
    if color.a <= 0.0 {
        discard;
    }

    if input.flags.y < 0.5 && input.flags.w < 0.5 {
        if drawing_mode != 0u {
            if drawing_mode == 1u {
                if wire <= 0.0 {
                    discard;
                }
                color = vec4<f32>(vec3<f32>(0.2745), color.a);
            } else {
                color = vec4<f32>(mix(color.rgb, vec3<f32>(0.2745), wire), color.a);
            }
        }
    }
    return color;
}
