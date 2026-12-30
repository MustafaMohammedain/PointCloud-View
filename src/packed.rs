use bytemuck::{Pod, Zeroable};

/// Bits per axis for a point's position inside its octree node.
///
/// 21 bits split a node into 2,097,152 steps: 1.4 mm for a 3 km root node, and half of that with every level below.
/// The 16 bits used before gave 4.6 cm there, which showed as wrong coordinates and rough surfaces close up.
pub const QUANT_BITS: u32 = 21;
pub const QUANT_STEPS: f64 = (1u32 << QUANT_BITS) as f64;
pub const QUANT_MAX: u32 = (1 << QUANT_BITS) - 1;

/// Steps per factor of two in the 8-bit code for the distance between neighbouring points.
const GAP_STEPS: f32 = 16.0;

/// One point as the GPU gets it: 16 bytes.
///
/// * word 0: x (21 bits), low 11 bits of y
/// * word 1: high 10 bits of y, z (21 bits)
/// * word 2: r, g, b, classification
/// * word 3: intensity (16 bits), gap code (8 bits), return number (4 bits), number of returns (4 bits)
#[repr(C)]
#[derive(Copy, Clone, Debug, Pod, Zeroable, PartialEq, Eq)]
pub struct PackedPoint {
    pub w: [u32; 4],
}

/// The attributes of a point, before packing.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct Attrs {
    pub rgb: [u8; 3],
    pub class: u8,
    pub intensity: u16,
    pub return_number: u8,
    pub returns: u8,
}

impl PackedPoint {
    #[inline]
    pub fn new(q: [u32; 3], a: Attrs) -> Self {
        let [x, y, z] = q;
        debug_assert!(x <= QUANT_MAX && y <= QUANT_MAX && z <= QUANT_MAX);
        Self {
            w: [
                x | (y << 21),
                (y >> 11) | (z << 10),
                u32::from_le_bytes([a.rgb[0], a.rgb[1], a.rgb[2], a.class]),
                a.intensity as u32
                    | ((a.return_number.min(15) as u32) << 24)
                    | ((a.returns.min(15) as u32) << 28),
            ],
        }
    }

    /// Position inside the node, in steps.
    #[inline]
    pub fn q(self) -> [u32; 3] {
        [
            self.w[0] & QUANT_MAX,
            (self.w[0] >> 21) | ((self.w[1] & 0x3FF) << 11),
            (self.w[1] >> 10) & QUANT_MAX,
        ]
    }

    #[inline]
    pub fn rgb(self) -> [u8; 3] {
        let b = self.w[2].to_le_bytes();
        [b[0], b[1], b[2]]
    }

    #[inline]
    pub fn class(self) -> u8 {
        (self.w[2] >> 24) as u8
    }

    #[inline]
    pub fn intensity(self) -> u16 {
        self.w[3] as u16
    }

    #[inline]
    pub fn return_number(self) -> u8 {
        ((self.w[3] >> 24) & 15) as u8
    }

    #[inline]
    pub fn returns(self) -> u8 {
        (self.w[3] >> 28) as u8
    }

    /// Stores the distance to the neighbouring points, as a fraction of the node's edge length.
    #[inline]
    pub fn set_gap(&mut self, fraction: f32) {
        self.w[3] = (self.w[3] & 0xFF00_FFFF) | (gap_code(fraction) << 16);
    }

    #[inline]
    pub fn gap_code(self) -> u32 {
        (self.w[3] >> 16) & 0xFF
    }

    /// There is no surface around it whose gaps could be closed, see `octree::mark_single`. The code of a gap as large as
    /// the node stands for this.
    #[inline]
    pub fn set_single(&mut self) {
        self.w[3] &= 0xFF00_FFFF;
    }

    #[cfg(test)]
    pub fn is_single(self) -> bool {
        self.gap_code() == 0
    }

    /// Distance to the neighbouring points as a fraction of the node's edge length. The shader works it out itself.
    #[cfg(test)]
    pub fn gap(self) -> f32 {
        gap_from_code(self.gap_code())
    }
}

/// Logarithm by the float's own exponent and a parabola for the rest (0.01 off at most). It runs once per point.
#[inline]
fn quick_log2(v: f32) -> f32 {
    let bits = v.to_bits();
    let m = f32::from_bits(bits & 0x007F_FFFF | 0x3F80_0000);
    (bits >> 23) as f32 - 127.0 + (-0.344_845 * m + 2.024_658) * m - 1.674_873
}

#[inline]
pub fn gap_code(fraction: f32) -> u32 {
    (-quick_log2(fraction.max(1e-6)) * GAP_STEPS + 0.5).clamp(0.0, 255.0) as u32
}

#[inline]
pub fn gap_from_code(code: u32) -> f32 {
    (-(code as f32) / GAP_STEPS).exp2()
}

/// Per-frame values for the point shader. Positions are relative to the render origin (the eye), not to the scene.
#[repr(C)]
#[derive(Copy, Clone, Debug, Default, Pod, Zeroable, PartialEq)]
pub struct SceneUniforms {
    pub view_proj: [[f32; 4]; 4],
    /// width px, height px, size of a point that stands alone, largest point px
    pub viewport: [f32; 4],
    /// px per metre where w is 1, factor from point distance to point size, brightness, fixed point size in px
    pub style: [f32; 4],
    /// colour mode, adaptive size, round points, hide points that stand alone
    pub flags: [u32; 4],
    /// elevation min, max (relative to the render origin), intensity min, max
    pub range: [f32; 4],
    /// xyz, enabled
    pub clip_min: [f32; 4],
    /// xyz, inverted
    pub clip_max: [f32; 4],
    /// lowest and highest elevation shown, relative to the render origin; one over the depth range of a parallel view;
    /// everything nearer than this is cut off
    pub band: [f32; 4],
    /// one bit for each of the 256 classes
    pub class_mask: [[u32; 4]; 2],
    /// place of the dividing line from -1 to 1, how often the colour ramp goes up or down, scan angle min, max
    pub more: [f32; 4],
}

/// One octree node of the current frame. The shader also uses these to find the finest node around a point.
#[repr(C)]
#[derive(Copy, Clone, Debug, Default, Pod, Zeroable, PartialEq)]
pub struct FrameNode {
    /// lower corner relative to the render origin
    pub origin: [f32; 3],
    /// edge length
    pub size: f32,
    /// distance between neighbouring points in the densest tenth of it
    pub gap: f32,
    /// bit 0: has colours; bits 2 and 3: only left (1) or right (2) of the dividing line; bits 4 to 7: fifths by which its
    /// points are farther apart, because some classes are hidden; bits 8 to 15: octants whose points
    /// stand alone; bits 16 to 19: number of the layer; bits 20 to 23: only every
    /// 2^n-th of its points is drawn; bits 24 to 31: gap code up to which its own points do
    pub flags: u32,
    /// bits 0 to 7: one per child that is drawn too; bits 8 to 15: gap code of its usual point; bits 16 to 23: octants in
    /// which the cloud has nothing finer; bits 24 to 31: code of the largest gap that is believed there
    pub child_mask: u32,
    /// slot of the first such child; the others follow it
    pub first_child: u32,
    /// place of the node in its octree
    pub key: [u32; 3],
    /// bits 0 to 7: its level; bits 8 to 15: the level of the cells in the air, see `air.rs`, 255 if there are none; bits 16
    /// to 31: number of the cloud
    pub place: u32,
}

/// Values for closing the gaps between points.
#[repr(C)]
#[derive(Copy, Clone, Debug, Default, Pod, Zeroable, PartialEq)]
pub struct GapUniforms {
    /// close gaps, parallel view, largest point px, depth of one pixel
    pub params: [f32; 4],
    /// near, far, camera distance, 0
    pub depth: [f32; 4],
}

/// Values for the light and the background.
#[repr(C)]
#[derive(Copy, Clone, Debug, Default, Pod, Zeroable, PartialEq)]
pub struct LightUniforms {
    /// strength of the edges (0 = off), radius px, parallel view, camera distance
    pub params: [f32; 4],
    /// near, far, metres per pixel at the distance 1 (perspective) or anywhere, sunlight from 0 to 1
    pub depth: [f32; 4],
    /// direction to the sun: right, up, towards the viewer
    pub sun: [f32; 4],
    /// how much the elevation grows to the right, upwards and away from the viewer; that of the eye
    pub rise: [f32; 4],
    /// distance of the contour lines (0 = none), width px, strength, 0
    pub lines: [f32; 4],
    pub top: [f32; 4],
    pub bottom: [f32; 4],
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packed_point_roundtrip_and_size() {
        assert_eq!(std::mem::size_of::<PackedPoint>(), 16);
        for q in [[0, 0, 0], [QUANT_MAX; 3], [1234, 1_056_789, 2_000_001], [QUANT_MAX, 0, 1], [2047, 2048, 1023]] {
            let a = Attrs { rgb: [12, 180, 244], class: 206, intensity: 55_000, return_number: 3, returns: 5 };
            let mut p = PackedPoint::new(q, a);
            assert_eq!(p.q(), q);
            p.set_gap(0.01);
            assert!((p.gap() / 0.01 - 1.0).abs() < 0.03, "{}", p.gap());
            assert_eq!(p.q(), q);
            assert_eq!((p.rgb(), p.class(), p.intensity()), (a.rgb, a.class, a.intensity));
            assert_eq!((p.return_number(), p.returns()), (3, 5));
        }
    }

    #[test]
    fn uniforms_match_wgsl_sizes() {
        assert_eq!(std::mem::size_of::<SceneUniforms>(), 64 + 7 * 16 + 32 + 16);
        assert_eq!(std::mem::size_of::<FrameNode>(), 48);
        assert_eq!(std::mem::size_of::<GapUniforms>(), 32);
        assert_eq!(std::mem::size_of::<LightUniforms>(), 112);
    }
}
