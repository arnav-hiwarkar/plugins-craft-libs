use craft_nn::{Shape, Tensor};

use super::onnx::{Attr, Graph};
use super::reference::{self, Conv};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Scale {
    Test,
    Spike,
}

pub struct Fixture {
    pub name: &'static str,
    pub onnx: Vec<u8>,
    pub inputs: Vec<Tensor>,
    pub expected: Vec<Tensor>,
    pub tolerance: f32,
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^= z >> 31;
        (z >> 40) as f32 / (1u64 << 24) as f32
    }

    fn unit(&mut self, n: usize) -> Vec<f32> {
        (0..n).map(|_| self.next()).collect()
    }

    fn weights(&mut self, n: usize, fan_in: usize) -> Vec<f32> {
        let scale = 1.0 / (fan_in as f32).sqrt();
        (0..n).map(|_| (self.next() * 2.0 - 1.0) * scale).collect()
    }
}

fn tensor(dims: &[usize], values: &[f32]) -> Tensor {
    match Shape::new(dims).and_then(|shape| Tensor::from_f32(shape, values)) {
        Ok(t) => t,
        Err(e) => panic!("fixture tensor {dims:?}: {e}"),
    }
}

struct ConvLayer {
    weight: Vec<f32>,
    bias: Vec<f32>,
    c_in: usize,
    c_out: usize,
    kernel: usize,
}

impl ConvLayer {
    fn new(rng: &mut Rng, c_in: usize, c_out: usize, kernel: usize) -> Self {
        let fan_in = c_in * kernel * kernel;
        ConvLayer { weight: rng.weights(c_out * fan_in, fan_in), bias: rng.weights(c_out, fan_in), c_in, c_out, kernel }
    }

    fn add(&self, graph: &mut Graph, name: &str, input: &str, output: &str, stride: usize) {
        let (w, b) = (format!("{name}_w"), format!("{name}_b"));
        graph.init_f32(&w, &[self.c_out, self.c_in, self.kernel, self.kernel], &self.weight);
        graph.init_f32(&b, &[self.c_out], &self.bias);
        let pad = (self.kernel / 2) as i64;
        graph.node(
            "Conv",
            &[input, &w, &b],
            &[output],
            vec![
                ("kernel_shape", Attr::Ints(vec![self.kernel as i64; 2])),
                ("pads", Attr::Ints(vec![pad; 4])),
                ("strides", Attr::Ints(vec![stride as i64; 2])),
            ],
        );
    }

    fn apply(&self, input: &[f32], h: usize, w: usize, stride: usize) -> (Vec<f32>, usize, usize) {
        let conv = Conv { weight: &self.weight, bias: &self.bias, c_out: self.c_out, kernel: self.kernel, stride, pad: self.kernel / 2 };
        reference::conv2d(input, self.c_in, h, w, &conv)
    }
}

fn upscale2x(rng: &mut Rng, h: usize, w: usize) -> Fixture {
    let conv = ConvLayer::new(rng, 3, 12, 3);
    let x = rng.unit(3 * h * w);
    let mut g = Graph::default();
    g.input("x", &[1, 3, h, w]);
    conv.add(&mut g, "c1", "x", "a", 1);
    g.node("Relu", &["a"], &["r"], vec![]);
    g.node("DepthToSpace", &["r"], &["y"], vec![("blocksize", Attr::Int(2)), ("mode", Attr::Str("DCR"))]);
    g.output("y", &[1, 3, 2 * h, 2 * w]);
    let (mut a, ..) = conv.apply(&x, h, w, 1);
    reference::relu(&mut a);
    let y = reference::depth_to_space_dcr(&a, 12, h, w, 2);
    Fixture {
        name: "upscale2x",
        onnx: g.model(),
        inputs: vec![tensor(&[1, 3, h, w], &x)],
        expected: vec![tensor(&[1, 3, 2 * h, 2 * w], &y)],
        tolerance: 0.0,
    }
}

fn denoise(rng: &mut Rng, h: usize, w: usize) -> Fixture {
    let (c1, c2) = (ConvLayer::new(rng, 3, 8, 3), ConvLayer::new(rng, 8, 3, 3));
    let x = rng.unit(3 * h * w);
    let mut g = Graph::default();
    g.input("x", &[1, 3, h, w]);
    c1.add(&mut g, "c1", "x", "a", 1);
    g.node("Relu", &["a"], &["r"], vec![]);
    c2.add(&mut g, "c2", "r", "b", 1);
    g.node("Add", &["b", "x"], &["y"], vec![]);
    g.output("y", &[1, 3, h, w]);
    let (mut a, ..) = c1.apply(&x, h, w, 1);
    reference::relu(&mut a);
    let (mut y, ..) = c2.apply(&a, h, w, 1);
    y.iter_mut().zip(&x).for_each(|(v, i)| *v += i);
    Fixture { name: "denoise", onnx: g.model(), inputs: vec![tensor(&[1, 3, h, w], &x)], expected: vec![tensor(&[1, 3, h, w], &y)], tolerance: 0.0 }
}

fn depth(rng: &mut Rng, h: usize, w: usize) -> Fixture {
    let (c1, c2) = (ConvLayer::new(rng, 3, 8, 3), ConvLayer::new(rng, 8, 1, 1));
    let x = rng.unit(3 * h * w);
    let mut g = Graph::default();
    g.input("x", &[1, 3, h, w]);
    c1.add(&mut g, "c1", "x", "a", 2);
    g.node("Relu", &["a"], &["r"], vec![]);
    g.init_f32("scales", &[4], &[1.0, 1.0, 2.0, 2.0]);
    g.node(
        "Resize",
        &["r", "", "scales"],
        &["u"],
        vec![("mode", Attr::Str("nearest")), ("coordinate_transformation_mode", Attr::Str("asymmetric")), ("nearest_mode", Attr::Str("floor"))],
    );
    c2.add(&mut g, "c2", "u", "b", 1);
    g.node("Sigmoid", &["b"], &["y"], vec![]);
    g.output("y", &[1, 1, h, w]);
    let (mut a, ah, aw) = c1.apply(&x, h, w, 2);
    reference::relu(&mut a);
    let u = reference::resize_nearest(&a, 8, ah, aw, 2);
    let (mut y, ..) = c2.apply(&u, 2 * ah, 2 * aw, 1);
    reference::sigmoid(&mut y);
    Fixture { name: "depth", onnx: g.model(), inputs: vec![tensor(&[1, 3, h, w], &x)], expected: vec![tensor(&[1, 1, h, w], &y)], tolerance: 0.0 }
}

fn matting(rng: &mut Rng, h: usize, w: usize) -> Fixture {
    let (c1, c2) = (ConvLayer::new(rng, 4, 8, 3), ConvLayer::new(rng, 8, 1, 3));
    let image = rng.unit(3 * h * w);
    let trimap = rng.unit(h * w);
    let mut g = Graph::default();
    g.input("image", &[1, 3, h, w]);
    g.input("trimap", &[1, 1, h, w]);
    g.node("Concat", &["image", "trimap"], &["x"], vec![("axis", Attr::Int(1))]);
    c1.add(&mut g, "c1", "x", "a", 1);
    g.node("Relu", &["a"], &["r"], vec![]);
    c2.add(&mut g, "c2", "r", "b", 1);
    g.node("Sigmoid", &["b"], &["alpha"], vec![]);
    g.output("alpha", &[1, 1, h, w]);
    let x = reference::concat_channels(&image, &trimap);
    let (mut a, ..) = c1.apply(&x, h, w, 1);
    reference::relu(&mut a);
    let (mut y, ..) = c2.apply(&a, h, w, 1);
    reference::sigmoid(&mut y);
    Fixture {
        name: "matting",
        onnx: g.model(),
        inputs: vec![tensor(&[1, 3, h, w], &image), tensor(&[1, 1, h, w], &trimap)],
        expected: vec![tensor(&[1, 1, h, w], &y)],
        tolerance: 0.0,
    }
}

fn stems(rng: &mut Rng, t: usize, f: usize, hidden: usize) -> Fixture {
    let w1 = rng.weights(f * hidden, f);
    let b1 = rng.weights(hidden, f);
    let w2 = rng.weights(hidden * 2 * f, hidden);
    let x = rng.unit(t * f);
    let mut g = Graph::default();
    g.input("spec", &[1, t, f]);
    g.init_f32("w1", &[f, hidden], &w1);
    g.init_f32("b1", &[hidden], &b1);
    g.init_f32("w2", &[hidden, 2 * f], &w2);
    g.init_i64("mask_shape", &[4], &[1, t as i64, 2, f as i64]);
    g.init_i64("spec_shape", &[4], &[1, t as i64, 1, f as i64]);
    g.node("MatMul", &["spec", "w1"], &["h0"], vec![]);
    g.node("Add", &["h0", "b1"], &["h1"], vec![]);
    g.node("Relu", &["h1"], &["h2"], vec![]);
    g.node("MatMul", &["h2", "w2"], &["m0"], vec![]);
    g.node("Reshape", &["m0", "mask_shape"], &["m1"], vec![]);
    g.node("Softmax", &["m1"], &["mask"], vec![("axis", Attr::Int(2))]);
    g.node("Reshape", &["spec", "spec_shape"], &["s1"], vec![]);
    g.node("Mul", &["mask", "s1"], &["stems"], vec![]);
    g.output("stems", &[1, t, 2, f]);
    let mut h = reference::matmul(&x, t, f, &w1, hidden);
    reference::add_row(&mut h, &b1);
    reference::relu(&mut h);
    let mut m = reference::matmul(&h, t, hidden, &w2, 2 * f);
    reference::softmax_pairs(&mut m, t, f);
    for ti in 0..t {
        for s in 0..2 {
            for fi in 0..f {
                m[(ti * 2 + s) * f + fi] *= x[ti * f + fi];
            }
        }
    }
    Fixture { name: "stems", onnx: g.model(), inputs: vec![tensor(&[1, t, f], &x)], expected: vec![tensor(&[1, t, 2, f], &m)], tolerance: 0.0 }
}

pub fn fixtures(scale: Scale) -> Vec<Fixture> {
    let (side, t, f, hidden, tolerance) = match scale {
        Scale::Test => (8, 4, 8, 16, 1e-4),
        Scale::Spike => (256, 512, 257, 256, 1e-3),
    };
    let mut rng = Rng(0x5eed_c4af_7000_0001);
    let mut all = vec![
        upscale2x(&mut rng, side, side),
        denoise(&mut rng, side, side),
        depth(&mut rng, side, side),
        matting(&mut rng, side, side),
        stems(&mut rng, t, f, hidden),
    ];
    all.iter_mut().for_each(|fixture| fixture.tolerance = tolerance);
    all
}

pub fn max_abs_error(actual: &Tensor, expected: &Tensor) -> f32 {
    actual.to_f32().iter().zip(expected.to_f32()).map(|(a, e)| (a - e).abs()).map(|d| if d.is_nan() { f32::INFINITY } else { d }).fold(0.0, f32::max)
}
