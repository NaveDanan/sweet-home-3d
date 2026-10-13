// Value-noise cloud field. World coordinates and wind offset are in km.
// UE integrates the returned inverse-metre extinction through the layer.
struct CloudNoise
{
    float hash(float3 p) { p = frac(p * 0.1031); p += dot(p, p.yzx + 33.33); return frac((p.x + p.y) * p.z); }
    float noise(float3 p)
    {
        float3 i = floor(p), f = frac(p); f = f * f * (3.0 - 2.0 * f);
        return lerp(lerp(lerp(hash(i), hash(i + float3(1,0,0)), f.x),
            lerp(hash(i + float3(0,1,0)), hash(i + float3(1,1,0)), f.x), f.y),
            lerp(lerp(hash(i + float3(0,0,1)), hash(i + float3(1,0,1)), f.x),
            lerp(hash(i + float3(0,1,1)), hash(i + float3(1,1,1)), f.x), f.y), f.z);
    }
    float fbm(float3 p)
    {
        return 0.5333 * noise(p) + 0.2667 * noise(p * 2.03 + 19.1)
            + 0.1333 * noise(p * 4.11 + 41.7) + 0.0667 * noise(p * 8.29 + 73.2);
    }
};
CloudNoise n;
if (Coverage < 0.001 || Height <= 0.0 || Height >= 1.0) return 0.0;
float3 p = WorldPosition * 0.00001;
// Upper cloud layers advect faster; offsets evolve continuously when wind changes.
p.xy -= WindOffsetKm.xy * (1.0 + 0.22 * Height);
p.z += Evolution * 0.0015;
// A coherent horizontal weather map creates genuine holes between cloud banks.
// Thresholding each 3D noise sample alone fills most sightlines with a veil.
float weather = n.fbm(float3(p.xy * 0.32, 2.73));
float weatherThreshold = lerp(0.76, 0.20, Coverage);
float cloudBank = smoothstep(weatherThreshold - 0.08, weatherThreshold + 0.08, weather);
float shape = n.fbm(p * float3(0.65, 0.65, 1.15));
float threshold = 0.36 + (weather - 0.5) * 0.16;
float body = saturate((shape - threshold) * 3.3);
// High coverage condenses a connected stratus deck rather than merely adding
// more isolated cumulus banks; low shape noise must not punch blue holes in it.
body = lerp(body, 0.36 + shape * 0.45, smoothstep(0.68, 0.94, Coverage)) * cloudBank;
// Flat condensation base and eroded rounded tops, without an opaque sheet.
float profile = smoothstep(0.0, 0.09, Height) * (1.0 - smoothstep(0.42 + body * 0.4, 1.0, Height));
float detail = n.fbm(p * 4.7 + float3(5.3, 17.8, Evolution * 0.003));
float erosion = (1.0 - detail) * lerp(0.24, 0.10, Coverage);
return max(0.0, body * profile - erosion * (1.0 - body)) * Density * 0.008;
