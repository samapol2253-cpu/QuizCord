#if NEW_SHADER_INTERFACE
    #define I in
    #define O out
    #define V(x) x
#else
    #define I attribute
    #define O varying
    #define V(x) vec3(x)
#endif

#ifdef GL_ES
    precision mediump float;
#endif

uniform vec2 u_screen_size;
// RustCord: physical pixels per point (a GpuShape's edge is one pixel wide).
uniform float u_pixels_per_point;
I vec2 a_pos;
I vec4 a_srgba; // 0-255 sRGB
I vec2 a_tc;
// RustCord: the GpuShape this vertex is a corner of (see epaint's mesh.rs):
// half the quad's size in points, then its radius and code as plain numbers.
I vec2 a_extent;
I vec2 a_shape;
O vec4 v_rgba_in_gamma;
O vec2 v_tc;
// RustCord: the pixel's place relative to the shape's centre (points); the
// shape's half size, corner radius and parameter (points); and its kind.
O vec2 v_shape_pos;
O vec4 v_shape;
O float v_shape_kind;

void main() {
    gl_Position = vec4(
                      2.0 * a_pos.x / u_screen_size.x - 1.0,
                      1.0 - 2.0 * a_pos.y / u_screen_size.y,
                      0.0,
                      1.0);
    v_rgba_in_gamma = a_srgba / 255.0;
    v_tc = a_tc;

    // RustCord: decode the GpuShape. Its quad reaches past the shape by a
    // margin worked out the same way as `GpuShape::margin`.
    float code = a_shape.y;
    float kind = mod(code, 4.0);
    float right = mod(floor(code / 4.0), 2.0);
    float down = mod(floor(code / 8.0), 2.0);
    float param = floor(code / 16.0) / 16.0;
    float pixel = 1.0 / u_pixels_per_point;
    float margin = kind > 2.5 ? 3.0 * param : (kind > 1.5 ? param + pixel : pixel);
    v_shape_pos = vec2(right * 2.0 - 1.0, down * 2.0 - 1.0) * a_extent;
    v_shape = vec4(a_extent - vec2(margin), a_shape.x / 16.0, param);
    v_shape_kind = kind;
}
