// Everything that is not glass: fills, strokes, shadows, text, icons, images.

struct Shape {
    rect: vec4f,
    uv: vec4f,          // texture coords, or gradient direction in xy
    color: vec4f,
    color2: vec4f,
    radius: vec2f,
    stroke: f32,
    soft: f32,
    clip: vec4f,
    kind: u32,
    mask: u32,
    power: f32,
    pad: f32,
};

@group(0) @binding(3) var<storage, read> shapes: array<Shape>;
@group(1) @binding(0) var glyphs: texture_2d<f32>;
@group(1) @binding(1) var sprites: texture_2d<f32>;
@group(2) @binding(0) var image: texture_2d<f32>;

const RRECT: u32 = 0u;
const GLYPH: u32 = 1u;
const SPRITE: u32 = 2u;
const IMAGE: u32 = 3u;
const ARC: u32 = 4u;
const LINE: u32 = 5u;
// The inside of glass drawn at half resolution: premultiplied, scaled up.
const HALF: u32 = 6u;
const NV12: u32 = 7u;
const WAVES: u32 = 8u;

// Same palette and resting curves as the software wallpaper. Only the
// wave geometry and the position of the highlights change over time.
fn waves(uv: vec2f, dark: f32, m: vec4f, pixel: vec2f) -> vec3f {
    let a = mix(vec3f(228,246,255), vec3f(11,22,51), dark);
    let b = mix(vec3f(202,192,255), vec3f(33,24,88), dark);
    let c = mix(vec3f(100,155,255), vec3f(24,77,157), dark);
    let d = mix(vec3f(236,255,255), vec3f(113,217,255), dark);
    let e = mix(vec3f(131,117,248), vec3f(117,93,250), dark);
    let f = mix(vec3f(190,234,255), vec3f(8,15,40), dark);
    let x = uv.x - 0.5;
    let t = vec4f(0,1,2,3);
    let glow = (uv - vec2f(0.12 + 0.065*m.y, 0.52 + 0.045*m.w)) * vec2f(3., 2.44949);
    var col = mix(mix(a, b, dot(uv,vec2f(0.68,0.32))), c, exp(-dot(glow,glow))*0.9);
    let bend = sin(x*4.6 + t*1.6 + m*0.25);
    let v = uv.y - (0.34 + 0.15*t + bend*(0.13 + 0.012*m.wxyz)
        - x*(0.16 + t*0.04) + 0.013*m.zwxy);
    let light = 0.5 + 0.5*cos(x*6.0 + t*2.0 + m.yzwx*0.56);
    let shine = light*light;
    let edge = array<vec3f,4>(d,d,e,d);
    let base = array<vec3f,4>(c,e,f,c);
    let rim = exp(-abs(v)*45.) * (0.08 + 0.32*shine);
    let silk = exp(-max(v,vec4f(0.))*9.) * (0.12 + 0.5*shine);
    let cover = clamp(v*G.size.y + 0.5, vec4f(0.), vec4f(1.)) * (0.26 + 0.15*t);
    for (var i = 0; i < 4; i++) {
        col = mix(col, mix(base[i], edge[i], silk[i]), cover[i]);
        col = mix(col, edge[i], rim[i]);
    }
    // Screen-space dither keeps long gradients smooth without temporal noise.
    let noise = fract(52.982 * fract(dot(pixel, vec2f(0.06711056, 0.00583715)))) - 0.5;
    return (col + noise) / 255.;
}

struct VOut {
    @builtin(position) pos: vec4f,
    @location(0) p: vec2f,
    @location(1) t: vec2f,
    // The shape, read here once a corner rather than in `fs` once a pixel. A phone GPU, an
    // Adreno 610 for one, takes longer for that read in every pixel than for the drawing.
    @location(2) @interpolate(flat) rect: vec4f,
    @location(3) @interpolate(flat) uv: vec4f,
    @location(4) @interpolate(flat) color: vec4f,
    @location(5) @interpolate(flat) color2: vec4f,
    // radius, stroke, soft
    @location(6) @interpolate(flat) edge: vec4f,
    @location(7) @interpolate(flat) clip: vec4f,
    // kind, mask, and the bits of power
    @location(8) @interpolate(flat) info: vec3u,
};

@vertex
fn vs(@builtin(vertex_index) vi: u32, @builtin(instance_index) ii: u32) -> VOut {
    let s = shapes[ii];
    let c = quad_corner(vi);
    var lo = s.rect.xy;
    var hi = s.rect.zw;
    if (s.kind == LINE) {
        let r = s.stroke + 1.0;
        lo = min(s.rect.xy, s.rect.zw) - r;
        hi = max(s.rect.xy, s.rect.zw) + r;
    } else if (s.kind == RRECT || s.kind == ARC) {
        let e = s.soft * 2.5 + 1.0;
        lo -= e;
        hi += e;
    }
    // Nothing shows outside the clip, so the GPU need not fill it: the rows of a list cut at its
    // edges, a shadow under a bar. Half a pixel more keeps the pixels on the clip's edge, which
    // `clip_coverage` lets through. An empty clip leaves no pixel at all.
    let lo0 = lo;
    let hi0 = hi;
    let cut0 = s.clip.xy - 0.5;
    let cut1 = s.clip.zw + 0.5;
    lo = min(max(lo, cut0), cut1);
    hi = min(max(hi, lo), cut1);
    var f = c;
    if (any(lo != lo0) || any(hi != hi0)) {
        f = (mix(lo, hi, c) - lo0) / max(hi0 - lo0, vec2f(1e-6));
    }
    var o: VOut;
    o.p = mix(lo, hi, c);
    o.t = mix(s.uv.xy, s.uv.zw, f);
    o.pos = to_ndc(o.p);
    o.rect = s.rect;
    o.uv = s.uv;
    o.color = s.color;
    o.color2 = s.color2;
    o.edge = vec4f(s.radius, s.stroke, s.soft);
    o.clip = s.clip;
    o.info = vec3u(s.kind, s.mask, bitcast<u32>(s.power));
    return o;
}

fn shape_of(in: VOut) -> Shape {
    return Shape(in.rect, in.uv, in.color, in.color2, in.edge.xy, in.edge.z, in.edge.w, in.clip,
        in.info.x, in.info.y, bitcast<f32>(in.info.z), 0.0);
}

// Every shape but wallpaper waves and video frames.
@fragment
fn fs(in: VOut) -> @location(0) vec4f {
    return shade(in, shape_of(in));
}

// Wallpaper waves and video frames have a pipeline of their own. In the one of every other
// shape, the registers they need would slow all of those down.
@fragment
fn fs_rich(in: VOut) -> @location(0) vec4f {
    let s = shape_of(in);
    let p = in.p;
    if (s.kind == WAVES) {
        let rgb = waves(in.t, s.color.r, s.color2, p);
        return vec4f(rgb, 1.) * s.color.a * clip_coverage(s.clip, p) * mask_coverage(s.mask, p);
    }
    if (s.kind == NV12) {
        // The aligned Y plane is followed by interleaved CbCr at half resolution.
        // Clamp to visible texel centres so the driver padding cannot bleed in.
        let dims = textureDimensions(image);
        let xy = clamp(in.t, vec2f(0.5), s.uv.zw - 0.5);
        // Full-range BT.709, matching the native video processor.
        let y = textureSampleLevel(image, samp, xy / vec2f(dims), 0.0).r;
        let uv = vec2i(i32(xy.x * 0.5)*2, i32(dims.y / 3u * 2u) + i32(xy.y * 0.5));
        let u = textureLoad(image, uv, 0).r - 128.0/255.0;
        let v = textureLoad(image, uv + vec2i(1,0), 0).r - 128.0/255.0;
        let rgb = clamp(vec3f(y + 1.5748*v, y - 0.187324*u - 0.468124*v, y + 1.8556*u), vec3f(0.), vec3f(1.));
        return vec4f(rgb, 1.) * s.color.a * clip_coverage(s.clip, p) * mask_coverage(s.mask, p);
    }
    return shade(in, s);
}

// Fills and text with no mask, which is most of what a window shows, have a pipeline of their
// own too: one this small keeps more pixels in flight on a phone GPU than `fs` can.
@fragment
fn fs_lean(in: VOut) -> @location(0) vec4f {
    let s = shape_of(in);
    var c: vec4f;
    if (s.kind == GLYPH) {
        c = glyph(s, in.t, in.p);
    } else {
        c = fill(s, in.p);
    }
    let a = c.a * clip_coverage(s.clip, in.p);
    return vec4f(c.rgb * a, a);
}

// The color of a glyph, its alpha times the coverage.
fn glyph(s: Shape, t: vec2f, p: vec2f) -> vec4f {
    let cov = textureSampleLevel(glyphs, samp, t, 0.0).r;
    var color = s.color;
    if (s.radius.y > 0.0) {
        let edge = s.radius.x;
        let amount = smoothstep(edge - s.radius.y, edge + s.radius.y, p.x);
        color = mix(s.color2, s.color, amount);
    }
    return vec4f(color.rgb, color.a * cov);
}

// How much of a pixel a rounded rectangle, its outline or its shadow covers.
fn rrect_coverage(s: Shape, p: vec2f) -> f32 {
    let center = (s.rect.xy + s.rect.zw) * 0.5;
    let half = (s.rect.zw - s.rect.xy) * 0.5;
    let d = sd_squircle(p - center, half, s.radius, s.power).x;
    if (s.stroke > 0.0) {
        return edge_aa(abs(d + s.stroke * 0.5) - s.stroke * 0.5);
    } else if (s.soft > 0.0) {
        return 1.0 / (1.0 + exp(d / (s.soft * 0.42)));
    }
    return edge_aa(d);
}

// The color of a rounded rectangle that is not an image, its alpha times the coverage.
fn fill(s: Shape, p: vec2f) -> vec4f {
    let cov = rrect_coverage(s, p);
    let half = (s.rect.zw - s.rect.xy) * 0.5;
    let t = clamp(dot((p - s.rect.xy) / max(half * 2.0, vec2f(1.0)), s.uv.xy), 0.0, 1.0);
    let color = mix(s.color, s.color2, t);
    return vec4f(color.rgb, color.a * cov);
}

fn shade(in: VOut, s: Shape) -> vec4f {
    let p = in.p;
    var cov = 1.0;
    var color = s.color;
    let center = (s.rect.xy + s.rect.zw) * 0.5;
    let half = (s.rect.zw - s.rect.xy) * 0.5;

    if (s.kind == HALF) {
        let t = textureSampleLevel(image, samp, in.t, 0.0);
        return t * clip_coverage(s.clip, p) * mask_coverage(s.mask, p);
    }
    if (s.kind == GLYPH) {
        let c = glyph(s, in.t, p);
        color = vec4f(c.rgb, 1.0);
        cov = c.a;
    } else if (s.kind == SPRITE) {
        let t = textureSampleLevel(sprites, samp, in.t, 0.0);
        color = vec4f(t.rgb / max(t.a, 1e-4), t.a * s.color.a);
    } else if (s.kind == LINE) {
        let a = s.rect.xy;
        let ab = s.rect.zw - a;
        let h = clamp(dot(p - a, ab) / max(dot(ab, ab), 1e-5), 0.0, 1.0);
        let d = length(p - a - ab * h) - s.stroke;
        cov = edge_aa(d);
    } else if (s.kind == ARC) {
        // radius.x = start angle, radius.y = sweep, round caps
        let q = p - center;
        let rr = min(half.x, half.y) - s.stroke;
        var ang = atan2(q.y, q.x) - s.radius.x;
        ang = ang - floor(ang / 6.2831853) * 6.2831853;
        var d: f32;
        if (ang <= s.radius.y) {
            d = abs(length(q) - rr) - s.stroke;
        } else {
            let e0 = vec2f(cos(s.radius.x), sin(s.radius.x)) * rr;
            let e = s.radius.x + s.radius.y;
            let e1 = vec2f(cos(e), sin(e)) * rr;
            d = min(length(q - e0), length(q - e1)) - s.stroke;
        }
        cov = edge_aa(d);
        // The round cap before the start keeps the start color.
        var at = clamp(ang / max(s.radius.y, 1e-3), 0.0, 1.0);
        if (ang > s.radius.y && 6.2831853 - ang < ang - s.radius.y) {
            at = 0.0;
        }
        color = mix(s.color, s.color2, at);
    } else if (s.kind != IMAGE) {
        let c = fill(s, p);
        color = vec4f(c.rgb, 1.0);
        cov = c.a;
    } else {
        cov = rrect_coverage(s, p);
        let texels = abs(s.uv.zw - s.uv.xy) * vec2f(textureDimensions(image));
        let ratio = texels / max(half * 2.0, vec2f(1.0));
        let lod = max(log2(max(max(ratio.x, ratio.y), 0.001)), 0.0);
        var t: vec4f;
        if (lod <= 0.0) {
            t = textureSampleLevel(image, samp, in.t, 0.0);
        } else if (G.quality > 2.5) {
            // Plain, for a GPU that cannot keep up: one sample of the mipmap closest in size.
            t = textureSampleLevel(image, samp, in.t, lod);
        } else {
            // The mipmap closest in size is a blurred one. Four samples of a finer one, spread
            // over the pixel, keep more detail and flicker less while the image moves.
            let fine = max(lod - 1.25, 0.0);
            let q = (s.uv.zw - s.uv.xy) / max(half * 2.0, vec2f(1.0)) * 0.2 * min(lod, 1.0);
            let r = vec2f(q.x, -q.y);
            t = (textureSampleLevel(image, samp, in.t + q, fine) + textureSampleLevel(image, samp, in.t - q, fine)
                + textureSampleLevel(image, samp, in.t + r, fine) + textureSampleLevel(image, samp, in.t - r, fine)) * 0.25;
        }
        color = vec4f(t.rgb * s.color.rgb, t.a * s.color.a);
    }

    let a = color.a * cov * clip_coverage(s.clip, p) * mask_coverage(s.mask, p);
    return vec4f(color.rgb * a, a);
}
