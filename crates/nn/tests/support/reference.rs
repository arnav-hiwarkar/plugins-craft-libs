pub struct Conv<'a> {
    pub weight: &'a [f32],
    pub bias: &'a [f32],
    pub c_out: usize,
    pub kernel: usize,
    pub stride: usize,
    pub pad: usize,
}

pub fn conv2d(input: &[f32], c_in: usize, h: usize, w: usize, conv: &Conv<'_>) -> (Vec<f32>, usize, usize) {
    let k = conv.kernel;
    let oh = (h + 2 * conv.pad - k) / conv.stride + 1;
    let ow = (w + 2 * conv.pad - k) / conv.stride + 1;
    let mut out = vec![0.0f32; conv.c_out * oh * ow];
    for co in 0..conv.c_out {
        for oy in 0..oh {
            for ox in 0..ow {
                let mut acc = f64::from(conv.bias[co]);
                for ci in 0..c_in {
                    for ky in 0..k {
                        for kx in 0..k {
                            let iy = (oy * conv.stride + ky) as isize - conv.pad as isize;
                            let ix = (ox * conv.stride + kx) as isize - conv.pad as isize;
                            if iy < 0 || ix < 0 || iy >= h as isize || ix >= w as isize {
                                continue;
                            }
                            let v = input[(ci * h + iy as usize) * w + ix as usize];
                            let wv = conv.weight[((co * c_in + ci) * k + ky) * k + kx];
                            acc += f64::from(v) * f64::from(wv);
                        }
                    }
                }
                out[(co * oh + oy) * ow + ox] = acc as f32;
            }
        }
    }
    (out, oh, ow)
}

pub fn relu(values: &mut [f32]) {
    values.iter_mut().for_each(|v| *v = v.max(0.0));
}

pub fn sigmoid(values: &mut [f32]) {
    values.iter_mut().for_each(|v| *v = 1.0 / (1.0 + (-*v).exp()));
}

pub fn depth_to_space_dcr(input: &[f32], c: usize, h: usize, w: usize, b: usize) -> Vec<f32> {
    let c_out = c / (b * b);
    let (oh, ow) = (h * b, w * b);
    let mut out = vec![0.0; c_out * oh * ow];
    for co in 0..c_out {
        for y in 0..h {
            for x in 0..w {
                for i in 0..b {
                    for j in 0..b {
                        let ci = (i * b + j) * c_out + co;
                        out[(co * oh + y * b + i) * ow + x * b + j] = input[(ci * h + y) * w + x];
                    }
                }
            }
        }
    }
    out
}

pub fn resize_nearest(input: &[f32], c: usize, h: usize, w: usize, scale: usize) -> Vec<f32> {
    let (oh, ow) = (h * scale, w * scale);
    let mut out = vec![0.0; c * oh * ow];
    for ch in 0..c {
        for y in 0..oh {
            for x in 0..ow {
                out[(ch * oh + y) * ow + x] = input[(ch * h + y / scale) * w + x / scale];
            }
        }
    }
    out
}

pub fn concat_channels(a: &[f32], b: &[f32]) -> Vec<f32> {
    a.iter().chain(b).copied().collect()
}

pub fn matmul(a: &[f32], rows: usize, inner: usize, b: &[f32], cols: usize) -> Vec<f32> {
    let mut out = vec![0.0; rows * cols];
    for r in 0..rows {
        for c in 0..cols {
            let acc: f64 = (0..inner).map(|k| f64::from(a[r * inner + k]) * f64::from(b[k * cols + c])).sum();
            out[r * cols + c] = acc as f32;
        }
    }
    out
}

pub fn add_row(values: &mut [f32], row: &[f32]) {
    for chunk in values.chunks_mut(row.len()) {
        chunk.iter_mut().zip(row).for_each(|(v, r)| *v += r);
    }
}

pub fn softmax_pairs(values: &mut [f32], t: usize, f: usize) {
    for ti in 0..t {
        for fi in 0..f {
            let a = ti * 2 * f + fi;
            let b = a + f;
            let m = values[a].max(values[b]);
            let (ea, eb) = ((values[a] - m).exp(), (values[b] - m).exp());
            values[a] = ea / (ea + eb);
            values[b] = eb / (ea + eb);
        }
    }
}
