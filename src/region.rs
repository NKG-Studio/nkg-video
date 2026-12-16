#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Region {
    // Texel boundaries, ordered top-left, top-right, bottom-left, bottom-right.
    pub corners: [[f32; 2]; 4],
    pub scale: f32,
}

impl Region {
    pub fn full(width: usize, height: usize) -> Self {
        Self {
            corners: [
                [0.0, 0.0],
                [width as f32, 0.0],
                [0.0, height as f32],
                [width as f32, height as f32],
            ],
            scale: 1.0,
        }
    }

    pub fn output_size(&self, width: usize, height: usize, limit: u32) -> Result<[u32; 2], String> {
        if !self.scale.is_finite() || self.scale <= 0.0 {
            return Err("缩放值必须是大于 0 的有限数字".into());
        }
        for [x, y] in self.corners {
            if !x.is_finite()
                || !y.is_finite()
                || x < 0.0
                || y < 0.0
                || x > width as f32
                || y > height as f32
            {
                return Err(format!("坐标必须位于 X: 0–{width}、Y: 0–{height} 内"));
            }
        }
        let [tl, tr, bl, br] = self.corners;
        let polygon = [tl, tr, br, bl];
        for i in 0..4 {
            let a = polygon[i];
            let b = polygon[(i + 1) % 4];
            let c = polygon[(i + 2) % 4];
            if (b[0] - a[0]) * (c[1] - b[1]) - (b[1] - a[1]) * (c[0] - b[0]) <= 0.0 {
                return Err("四角必须按左上、右上、右下、左下围成凸四边形，不能交叉或重合".into());
            }
        }
        let distance = |a: [f32; 2], b: [f32; 2]| (a[0] - b[0]).hypot(a[1] - b[1]);
        let w = ((distance(tl, tr) + distance(bl, br)) * 0.5 * self.scale)
            .round()
            .max(1.0);
        let h = ((distance(tl, bl) + distance(tr, br)) * 0.5 * self.scale)
            .round()
            .max(1.0);
        if !w.is_finite()
            || !h.is_finite()
            || w > limit as f32
            || h > limit as f32
            || w as f64 * h as f64 * 4.0 > 256.0 * 1024.0 * 1024.0
        {
            return Err(format!(
                "输出分辨率过大：单边最多 {limit}，输出纹理最多 256 MiB，请减小缩放值"
            ));
        }
        Ok([w as u32, h as u32])
    }

    pub fn parameters(&self, size: [u32; 2]) -> [f32; 12] {
        let [tl, tr, bl, br] = self.corners;
        [
            tl[0],
            tl[1],
            tr[0],
            tr[1],
            bl[0],
            bl[1],
            br[0],
            br[1],
            size[0] as f32,
            size[1] as f32,
            0.0,
            0.0,
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn region_dimensions_and_validation() {
        let mut region = Region::full(1920, 1080);
        assert_eq!(region.output_size(1920, 1080, 8192).unwrap(), [1920, 1080]);
        region.corners = [[100.0, 50.0], [900.0, 50.0], [100.0, 650.0], [900.0, 650.0]];
        for (scale, expected) in [(0.5, [400, 300]), (2.0, [1600, 1200])] {
            region.scale = scale;
            assert_eq!(region.output_size(1920, 1080, 8192).unwrap(), expected);
        }
        for scale in [0.0, -1.0, f32::NAN, f32::INFINITY, 1000.0] {
            region.scale = scale;
            assert!(region.output_size(1920, 1080, 8192).is_err());
        }
        region = Region::full(1920, 1080);
        region.corners.swap(2, 3);
        assert!(region.output_size(1920, 1080, 8192).is_err());
        region = Region::full(1920, 1080);
        region.corners[0] = region.corners[1];
        assert!(region.output_size(1920, 1080, 8192).is_err());
        for value in [-1.0, 1921.0, f32::NAN, f32::INFINITY] {
            region = Region::full(1920, 1080);
            region.corners[0][0] = value;
            assert!(region.output_size(1920, 1080, 8192).is_err());
        }
        region = Region::full(8192, 8192);
        region.scale = 2.0;
        assert!(region.output_size(8192, 8192, 16384).is_err());
        let skewed = Region {
            corners: [[10.0, 0.0], [90.0, 0.0], [0.0, 100.0], [100.0, 100.0]],
            scale: 1.0,
        };
        assert_eq!(skewed.output_size(100, 100, 8192).unwrap(), [90, 100]);
    }
}
