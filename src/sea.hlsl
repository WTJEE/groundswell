// The waves of a bar. Every point is worked out here, by the graphics card, from a handful of
// numbers. They are the same waves as in dust.rs.
cbuffer Sea : register(b0) {
    float2 area;    // the picture in pixels
    float wide;     // the bar, unscaled
    float high;     // the bar in pixels, at the foot of the picture
    float scale;
    float bright;
    uint rows;
    uint points;    // points in one row
    float4 turn;    // how far each swell has moved, as angles
    float grains;   // time for the single grains
    float tall;     // height of the waves, 1 as they always were
    float light;
    float late;     // how long ago the latest sound came, 1 for a whole step
    uint shore;     // at the foot of a window instead of in a bar, see `hills` in dust.rs
    float rise;     // how far they have risen in a new window
    float below;    // rows of the picture below the foot
    float spare;
    float4 ground;  // and how much of the veil is there
    float4 blue, pale;
    float4 past[64];    // how loud it was, the latest first
};
static const float TAU = 6.2831853;
static const float STEP = 13;   // how far a sound travels in one step, as in dust.rs

struct Point {
    float4 at : SV_Position;
    float2 from : TEXCOORD0;
    nointerpolation float light : TEXCOORD1;
};

float random(inout uint s) {
    s = s * 747796405u + 2891336453u;
    uint w = ((s >> ((s >> 28) + 4)) ^ s) * 277803737u;
    return float((w >> 22) ^ w) / 4294967296.0;
}

float heard(uint i) { return i < 256 ? past[i >> 2][i & 3] : 0; }

float loud(float far) {
    float f = far / STEP + 1 - late;
    uint i = uint(f);
    return lerp(heard(i), heard(i + 1), frac(f)) * max(1 - far / 1700, 0.25);
}

Point points_vs(uint corner : SV_VertexID, uint n : SV_InstanceID) {
    float x, y, v;
    if (n < rows * points) {
        uint row = n / points;
        float d = row / float(rows - 1), step = wide / points;
        x = (n % points + 0.5) * step;
        float l = loud(abs(x - wide / 2)), a = x * 0.01;
        float wave = dot(sin(float3(a * 1.5 - turn.x + d * 2.2, a * 3.3 + turn.y + d * 3.1, a * 6.1 - turn.z + d)), float3(0.62, 0.26, 0.12));
        // From below the edge up to the top, so that the whole bar is water.
        y = 1.02 - tall * (0.78 * d * (0.84 + 0.16 * l) + (0.13 + 0.26 * l) * (0.55 + 0.45 * d) * (wave + 0.42));
        v = (640 + 720 * l) * (1 - 0.45 * d) * (0.35 + 0.65 * smoothstep(0, 1, wave * 0.6 + 0.5));
        x += row % 2 ? 2.3 : 0;
        if (shore) {
            x = (n % points + (row % 2 ? 1 : 0.5)) * step;
            wave = dot(sin(float3(a * 0.9 - turn.x + d * 2.3, a * 2 + turn.y + d * 3.4, a * 4.1 - turn.z + d)), float3(0.62, 0.26, 0.12));
            y = 0.99 - 0.60 * d * rise - (0.10 + 0.17 * d) * (wave + 0.35) * rise;
            v = 520 * rise * (1 - 0.80 * d) * (0.35 + 0.65 * smoothstep(0, 1, wave * 0.6 + 0.5));
        }
    } else {
        // Single grains leave the water, rise and go out.
        uint s = n * 7919u;
        float place = random(s), beat = random(s), fast = floor(random(s) * 15);
        float life = frac(grains * (10 + fast) / 200 + beat);
        x = place * wide + sin(turn.w + beat * TAU) * 9 + (fast / 14 - 0.5) * 40 * life;
        x -= wide * floor(x / wide);
        y = 0.98 - 0.94 * life;
        v = 1250 * sin(life * TAU / 2) * (0.35 + 0.65 * beat);
    }
    float2 c = float2(corner & 1, corner >> 1) * 2 - 1;
    float2 p = float2(x * scale, area.y - below - high + y * high) + 0.5 + c * 2.4;
    Point o;
    o.at = float4(p.x / area.x * 2 - 1, 1 - p.y / area.y * 2, 0, 1);
    o.from = c * 2.4;
    o.light = v * light * bright;
    return o;
}

float points_ps(Point p) : SV_Target {
    return p.light * exp(-1.04 * dot(p.from, p.from));
}

Texture2D<float> plane : register(t0);

float4 colour_vs(uint n : SV_VertexID) : SV_Position {
    return float4(n == 1 ? 3 : -1, n == 2 ? -3 : 1, 0, 1);
}

// First a veil, dark enough for the dust and for every word on it, whatever picture lies behind.
// Then the dust: brightness is how much a point covers, and only where a lot of light meets is it pale.
float4 colour_ps(float4 at : SV_Position) : SV_Target {
    float down = (at.y - area.y + below + high) / high;
    if (down < 0 && !shore) return 0;
    float veil = ground.a * lerp(0.34, 0.74, down);
    float v = saturate(plane.Load(int3(at.xy, 0))), dust = min(v * 2.507, 1);
    float3 c = lerp(blue.rgb, pale.rgb, saturate((v - 0.6) / 0.4));
    // A window has its ground here, and the waves stay behind what stands on it.
    if (shore) return float4(lerp(ground.rgb, c, dust * 0.75), 1);
    return float4(ground.rgb * veil * (1 - dust) + c * dust, veil + dust - veil * dust);
}
