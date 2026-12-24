#ifdef GL_ES
    precision mediump float;
#endif

uniform sampler2D u_sampler;

// RustCord: how to draw glyphs. 0: this isn't the font texture; 1: grayscale
// antialiasing; 2: LCD subpixel antialiasing, red on the left; 3: blue on the left.
uniform float u_font;
// RustCord: (the width of a font texel, the v where the glyph rows start).
uniform vec2 u_font_texel;

// RustCord: physical pixels per point, for GpuShape edges.
uniform float u_pixels_per_point;

#if NEW_SHADER_INTERFACE
    in vec4 v_rgba_in_gamma;
    in vec2 v_tc;
    in vec2 v_shape_pos;
    in vec4 v_shape;
    in float v_shape_kind;
    #if DUAL_SOURCE
        // The second output is how much of the background each colour
        // channel loses (dual-source blending), which LCD text needs.
        layout(location = 0, index = 0) out vec4 f_color;
        layout(location = 0, index = 1) out vec4 f_blend;
    #else
        out vec4 f_color;
    #endif
    // a dirty hack applied to support webGL2
    #define gl_FragColor f_color
    #define texture2D texture
#else
    varying vec4 v_rgba_in_gamma;
    varying vec2 v_tc;
    varying vec2 v_shape_pos;
    varying vec4 v_shape;
    varying float v_shape_kind;
#endif

// -----------------------------------------------
// RustCord: GpuShapes (rounded rectangles, their outlines and shadows; see
// epaint's mesh.rs), drawn per pixel instead of tessellated.

// Signed distance (points) from a rounded rectangle's edge, negative inside.
float rounded_box_distance(vec2 p, vec2 half_size, float radius) {
    vec2 q = abs(p) - half_size + vec2(radius);
    return length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - radius;
}

// The error function, to within 5e-4 (Abramowitz and Stegun 7.1.27).
vec2 erf2(vec2 x) {
    vec2 s = sign(x);
    vec2 a = abs(x);
    vec2 t = 1.0 + (0.278393 + (0.230389 + 0.078108 * (a * a)) * a) * a;
    t *= t;
    return s - s / (t * t);
}

float gaussian(float x, float sigma) {
    return exp(-(x * x) / (2.0 * sigma * sigma)) / (2.5066283 * sigma);
}

// A rounded rectangle blurred by a Gaussian (CSS box-shadow: sigma is half
// the blur radius), after Evan Wallace's "fast rounded rectangle shadows":
// exact across each row, four samples down the blur.
float shadow_row(float x, float y, float sigma, float radius, vec2 half_size) {
    float delta = min(half_size.y - radius - abs(y), 0.0);
    float curved = half_size.x - radius + sqrt(max(0.0, radius * radius - delta * delta));
    vec2 integral = 0.5 + 0.5 * erf2((x + vec2(-curved, curved)) * (0.70710678 / sigma));
    return integral.y - integral.x;
}

float rounded_box_shadow(vec2 p, vec2 half_size, float radius, float sigma) {
    float start = clamp(-3.0 * sigma, p.y - half_size.y, p.y + half_size.y);
    float end = clamp(3.0 * sigma, p.y - half_size.y, p.y + half_size.y);
    // (Not called `step`: that is a built-in function's name.)
    float dy = (end - start) / 4.0;
    float y = start + dy * 0.5;
    float value = 0.0;
    for (int i = 0; i < 4; i++) {
        value += shadow_row(p.x, p.y - y, sigma, radius, half_size) * gaussian(y, sigma) * dy;
        y += dy;
    }
    return value;
}

// How much of this pixel the GpuShape covers. Edges fade over one pixel,
// centred on the edge, as egui's feathering does.
float gpu_shape_coverage() {
    vec2 half_size = v_shape.xy;
    float radius = v_shape.z;
    float param = v_shape.w;
    if (v_shape_kind > 2.5) {
        return rounded_box_shadow(v_shape_pos, half_size, radius, param);
    }
    float d = rounded_box_distance(v_shape_pos, half_size, radius) * u_pixels_per_point;
    float inside = clamp(0.5 - d, 0.0, 1.0);
    if (v_shape_kind > 1.5) {
        // The outline: from the edge out to `param` points outside it.
        return clamp(0.5 - d + param * u_pixels_per_point, 0.0, 1.0) - inside;
    }
    return inside;
}

// -----------------------------------------------
// Adapted from
// https://www.shadertoy.com/view/llVGzG
// Originally presented in:
// Jimenez 2014, "Next Generation Post-Processing in Call of Duty"
//
// A good overview can be found in
// https://blog.demofox.org/2022/01/01/interleaved-gradient-noise-a-different-kind-of-low-discrepancy-sequence/
// via https://github.com/rerun-io/rerun/
float interleaved_gradient_noise(vec2 n) {
    float f = 0.06711056 * n.x + 0.00583715 * n.y;
    return fract(52.9829189 * fract(f));
}

vec3 dither_interleaved(vec3 rgb, float levels) {
    float noise = interleaved_gradient_noise(gl_FragCoord.xy);
    // scale down the noise slightly to ensure flat colors aren't getting dithered
    noise = (noise - 0.5) * 0.95;
    return rgb + noise / (levels - 1.0);
}

// 0-1 sRGB gamma  from  0-1 linear
vec3 srgb_gamma_from_linear(vec3 rgb) {
    bvec3 cutoff = lessThan(rgb, vec3(0.0031308));
    vec3 lower = rgb * vec3(12.92);
    vec3 higher = vec3(1.055) * pow(rgb, vec3(1.0 / 2.4)) - vec3(0.055);
    return mix(higher, lower, vec3(cutoff));
}

// 0-1 sRGBA gamma  from  0-1 linear
vec4 srgba_gamma_from_linear(vec4 rgba) {
    return vec4(srgb_gamma_from_linear(rgba.rgb), rgba.a);
}

// RustCord: the coverage gamma of mask glyphs (see main). Chrome fills a
// background-clip: text mask with its plain coverage: a gradient name had
// the same ink per row as Discord's (2026-12-01) at 1.0, 15 % more at 0.40.
#define MASK_GAMMA 1.0

// RustCord: the font texture holds coverage ^ 0.45 (the weight Chrome gives
// Discord's text); this is the coverage itself.
float glyph_coverage(vec2 tc) {
    return pow(texture2D(u_sampler, tc).a, 1.0 / 0.45);
}

void main() {
    // A negative v marks a glyph that is never drawn with LCD antialiasing.
    // RustCord: a u moved up by 2 marks a glyph that is a mask for a fill
    // (Discord's gradient names, CSS background-clip: text), which Chrome
    // draws without the extra weight it gives ordinary text.
    bool mask = v_tc.x >= 2.0;
    vec2 tc = vec2(mask ? v_tc.x - 2.0 : v_tc.x, abs(v_tc.y));

#if SRGB_TEXTURES
    vec4 texture_in_gamma = srgba_gamma_from_linear(texture2D(u_sampler, tc));
#else
    vec4 texture_in_gamma = texture2D(u_sampler, tc);
#endif

    // We multiply the colors in gamma space, because that's the only way to get text to look right.
    vec4 frag_color_gamma = v_rgba_in_gamma * texture_in_gamma;
    if (v_shape_kind > 0.5) {
        frag_color_gamma *= gpu_shape_coverage();
    }
    vec3 blend = vec3(frag_color_gamma.a);

    // RustCord: glyph images have three texels per pixel, one per LCD
    // subpixel. `d` is one subpixel to the right on screen.
#if DUAL_SOURCE
    vec2 d = dFdx(tc) / 3.0;
#else
    vec2 d = vec2(u_font_texel.x, 0.0);
#endif
    if (u_font > 0.5 && tc.y >= u_font_texel.y) {
        float s1 = glyph_coverage(tc - 2.0 * d);
        float s2 = glyph_coverage(tc - d);
        float s3 = glyph_coverage(tc);
        float s4 = glyph_coverage(tc + d);
        float s5 = glyph_coverage(tc + 2.0 * d);
        vec3 coverage;
        if (u_font > 1.5 && v_tc.y >= 0.0) {
            // Each channel takes its own subpixel, with an eighth of each
            // neighbour: the colour fringes this leaves are as strong as
            // ClearType's in Discord's app (measured on its channel list).
            float left = 0.125 * (s1 + s3) + 0.75 * s2;
            float mid = 0.125 * (s2 + s4) + 0.75 * s3;
            float right = 0.125 * (s3 + s5) + 0.75 * s4;
            coverage = u_font > 2.5 ? vec3(right, mid, left) : vec3(left, mid, right);
        } else {
            coverage = vec3((s2 + s3 + s4) / 3.0);
        }
        // RustCord: the weight Chrome gives Discord's text. 0.40 since glyphs
        // are hinted like Chrome's (measured 2026-11-17 against the web
        // client: same ink per row of a line); 0.45 fitted the unhinted ones.
        coverage = pow(coverage, vec3(mask ? MASK_GAMMA : 0.40));
        blend = v_rgba_in_gamma.a * coverage;
        frag_color_gamma = vec4(v_rgba_in_gamma.rgb * coverage, (blend.r + blend.g + blend.b) / 3.0);
    }

    // Dither the float color down to eight bits to reduce banding.
    // This step is optional for egui backends.
#if DITHERING
    frag_color_gamma.rgb = dither_interleaved(frag_color_gamma.rgb, 256.);
#endif
    gl_FragColor = frag_color_gamma;
#if DUAL_SOURCE
    f_blend = vec4(blend, frag_color_gamma.a);
#endif
}
