use half::f16;

use crate::error::NnError;

pub const MAX_RANK: usize = 8;
pub const MAX_ELEMENTS: usize = 1 << 30;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DType {
    F32,
    F16,
    U8,
    I32,
    I64,
}

impl DType {
    pub fn size(self) -> usize {
        match self {
            DType::U8 => 1,
            DType::F16 => 2,
            DType::F32 | DType::I32 => 4,
            DType::I64 => 8,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Shape(Vec<usize>);

impl Shape {
    pub fn new(dims: &[usize]) -> Result<Shape, NnError> {
        if dims.len() > MAX_RANK {
            return Err(NnError::Rank(dims.len()));
        }
        let elements = dims.iter().try_fold(1usize, |acc, &d| acc.checked_mul(d)).ok_or(NnError::TooManyElements)?;
        if elements > MAX_ELEMENTS {
            return Err(NnError::TooManyElements);
        }
        Ok(Shape(dims.to_vec()))
    }

    pub fn dims(&self) -> &[usize] {
        &self.0
    }

    pub fn elements(&self) -> usize {
        self.0.iter().product()
    }

    fn byte_len(&self, dtype: DType) -> usize {
        self.elements() * dtype.size()
    }
}

#[derive(Debug, Clone)]
pub struct TensorView<'a> {
    dtype: DType,
    shape: Shape,
    bytes: &'a [u8],
}

#[derive(Debug, Clone, PartialEq)]
pub struct Tensor {
    dtype: DType,
    shape: Shape,
    bytes: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PixelFormat {
    Rgba8,
    Rgba16F,
    Rgba32F,
}

impl PixelFormat {
    fn dtype(self) -> DType {
        match self {
            PixelFormat::Rgba8 => DType::U8,
            PixelFormat::Rgba16F => DType::F16,
            PixelFormat::Rgba32F => DType::F32,
        }
    }

    fn pixel_bytes(self) -> usize {
        self.dtype().size() * 4
    }
}

#[derive(Debug, Clone, Copy)]
pub struct ImageView<'a> {
    width: usize,
    height: usize,
    row_bytes: usize,
    format: PixelFormat,
    bytes: &'a [u8],
}

#[derive(Debug, Clone, PartialEq)]
pub struct Image {
    width: usize,
    height: usize,
    format: PixelFormat,
    bytes: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Order {
    Nchw,
    Nhwc,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ImageLayout {
    pub order: Order,
    pub channels: usize,
    pub mean: [f32; 4],
    pub std: [f32; 4],
}

impl ImageLayout {
    pub fn unit(order: Order, channels: usize) -> Self {
        ImageLayout { order, channels, mean: [0.0; 4], std: [1.0; 4] }
    }

    fn checked(&self) -> Result<(), NnError> {
        if !matches!(self.channels, 1 | 3 | 4) {
            return Err(NnError::Layout("channels must be 1, 3 or 4"));
        }
        if self.std.iter().any(|s| !s.is_finite() || *s == 0.0) || self.mean.iter().any(|m| !m.is_finite()) {
            return Err(NnError::Layout("mean and std must be finite and std non-zero"));
        }
        Ok(())
    }

    fn dims(&self, height: usize, width: usize) -> [usize; 4] {
        match self.order {
            Order::Nchw => [1, self.channels, height, width],
            Order::Nhwc => [1, height, width, self.channels],
        }
    }

    fn index(&self, c: usize, y: usize, x: usize, height: usize, width: usize) -> usize {
        match self.order {
            Order::Nchw => (c * height + y) * width + x,
            Order::Nhwc => (y * width + x) * self.channels + c,
        }
    }
}

fn checked_len(shape: &Shape, dtype: DType, actual: usize) -> Result<(), NnError> {
    let expected = shape.byte_len(dtype);
    if expected != actual {
        return Err(NnError::LengthMismatch { expected, actual });
    }
    Ok(())
}

fn read_f32(dtype: DType, bytes: &[u8], index: usize) -> f32 {
    let size = dtype.size();
    let at = &bytes[index * size..(index + 1) * size];
    match dtype {
        DType::U8 => f32::from(at[0]),
        DType::F16 => f16::from_ne_bytes([at[0], at[1]]).to_f32(),
        DType::F32 => f32::from_ne_bytes([at[0], at[1], at[2], at[3]]),
        DType::I32 => i32::from_ne_bytes([at[0], at[1], at[2], at[3]]) as f32,
        DType::I64 => i64::from_ne_bytes([at[0], at[1], at[2], at[3], at[4], at[5], at[6], at[7]]) as f32,
    }
}

impl<'a> TensorView<'a> {
    pub fn new(dtype: DType, shape: Shape, bytes: &'a [u8]) -> Result<Self, NnError> {
        checked_len(&shape, dtype, bytes.len())?;
        Ok(TensorView { dtype, shape, bytes })
    }

    pub fn from_image(image: &ImageView<'a>) -> Result<Self, NnError> {
        if image.row_bytes != image.width * image.format.pixel_bytes() {
            return Err(NnError::NotContiguous);
        }
        TensorView::new(image.format.dtype(), Shape::new(&[1, image.height, image.width, 4])?, image.bytes)
    }

    pub fn dtype(&self) -> DType {
        self.dtype
    }

    pub fn shape(&self) -> &Shape {
        &self.shape
    }

    pub fn bytes(&self) -> &'a [u8] {
        self.bytes
    }

    pub fn to_tensor(&self) -> Tensor {
        Tensor { dtype: self.dtype, shape: self.shape.clone(), bytes: self.bytes.to_vec() }
    }
}

impl Tensor {
    pub fn new(dtype: DType, shape: Shape, bytes: Vec<u8>) -> Result<Self, NnError> {
        checked_len(&shape, dtype, bytes.len())?;
        Ok(Tensor { dtype, shape, bytes })
    }

    pub fn from_f32(shape: Shape, values: &[f32]) -> Result<Self, NnError> {
        let bytes: Vec<u8> = values.iter().flat_map(|v| v.to_ne_bytes()).collect();
        Tensor::new(DType::F32, shape, bytes)
    }

    pub fn dtype(&self) -> DType {
        self.dtype
    }

    pub fn shape(&self) -> &Shape {
        &self.shape
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    pub fn view(&self) -> TensorView<'_> {
        TensorView { dtype: self.dtype, shape: self.shape.clone(), bytes: &self.bytes }
    }

    pub fn to_f32(&self) -> Vec<f32> {
        (0..self.shape.elements()).map(|i| read_f32(self.dtype, &self.bytes, i)).collect()
    }

    pub fn from_image(image: &ImageView<'_>, layout: &ImageLayout) -> Result<Tensor, NnError> {
        layout.checked()?;
        let (height, width) = (image.height, image.width);
        let shape = Shape::new(&layout.dims(height, width))?;
        let mut values = vec![0.0f32; shape.elements()];
        for y in 0..height {
            for x in 0..width {
                let rgba = image.pixel(x, y);
                let source = if layout.channels == 1 { [0.2126 * rgba[0] + 0.7152 * rgba[1] + 0.0722 * rgba[2], 0.0, 0.0, 0.0] } else { rgba };
                for c in 0..layout.channels {
                    values[layout.index(c, y, x, height, width)] = (source[c] - layout.mean[c]) / layout.std[c];
                }
            }
        }
        Tensor::from_f32(shape, &values)
    }

    pub fn to_image(&self, layout: &ImageLayout, format: PixelFormat) -> Result<Image, NnError> {
        layout.checked()?;
        let dims = self.shape.dims();
        let (height, width) = match (layout.order, dims) {
            (Order::Nchw, [1, c, h, w]) | (Order::Nhwc, [1, h, w, c]) if *c == layout.channels => (*h, *w),
            _ => return Err(NnError::Layout("tensor is not [1, C, H, W] or [1, H, W, C] with the layout's channels")),
        };
        let scale = if self.dtype == DType::U8 { 1.0 / 255.0 } else { 1.0 };
        let mut image = Image::blank(width, height, format)?;
        for y in 0..height {
            for x in 0..width {
                let mut rgba = [0.0, 0.0, 0.0, 1.0];
                for (c, value) in rgba.iter_mut().enumerate().take(layout.channels) {
                    *value = read_f32(self.dtype, &self.bytes, layout.index(c, y, x, height, width)) * scale * layout.std[c] + layout.mean[c];
                }
                if layout.channels == 1 {
                    rgba = [rgba[0], rgba[0], rgba[0], 1.0];
                }
                image.put(x, y, rgba);
            }
        }
        Ok(image)
    }
}

impl<'a> ImageView<'a> {
    pub fn new(width: u32, height: u32, row_bytes: usize, format: PixelFormat, bytes: &'a [u8]) -> Result<Self, NnError> {
        let (width, height) = (width as usize, height as usize);
        let packed = width.checked_mul(format.pixel_bytes()).ok_or(NnError::TooManyElements)?;
        if row_bytes < packed {
            return Err(NnError::Layout("row_bytes is shorter than a row"));
        }
        let expected = match height {
            0 => 0,
            h => row_bytes.checked_mul(h - 1).and_then(|n| n.checked_add(packed)).ok_or(NnError::TooManyElements)?,
        };
        if bytes.len() < expected {
            return Err(NnError::LengthMismatch { expected, actual: bytes.len() });
        }
        Shape::new(&[1, height, width, 4])?;
        Ok(ImageView { width, height, row_bytes, format, bytes: &bytes[..expected] })
    }

    pub fn width(&self) -> usize {
        self.width
    }

    pub fn height(&self) -> usize {
        self.height
    }

    pub fn format(&self) -> PixelFormat {
        self.format
    }

    pub fn bytes(&self) -> &'a [u8] {
        self.bytes
    }

    fn pixel(&self, x: usize, y: usize) -> [f32; 4] {
        let dtype = self.format.dtype();
        let row = &self.bytes[y * self.row_bytes..];
        let scale = if dtype == DType::U8 { 1.0 / 255.0 } else { 1.0 };
        let mut out = [0.0; 4];
        for (c, value) in out.iter_mut().enumerate() {
            *value = read_f32(dtype, row, x * 4 + c) * scale;
        }
        out
    }
}

impl Image {
    fn blank(width: usize, height: usize, format: PixelFormat) -> Result<Self, NnError> {
        let len = Shape::new(&[1, height, width, 4])?.byte_len(format.dtype());
        Ok(Image { width, height, format, bytes: vec![0; len] })
    }

    fn put(&mut self, x: usize, y: usize, rgba: [f32; 4]) {
        let size = self.format.dtype().size();
        let at = (y * self.width + x) * 4 * size;
        for (c, value) in rgba.into_iter().enumerate() {
            let out = &mut self.bytes[at + c * size..at + (c + 1) * size];
            match self.format {
                PixelFormat::Rgba8 => out[0] = (value.clamp(0.0, 1.0) * 255.0).round() as u8,
                PixelFormat::Rgba16F => out.copy_from_slice(&f16::from_f32(value).to_ne_bytes()),
                PixelFormat::Rgba32F => out.copy_from_slice(&value.to_ne_bytes()),
            }
        }
    }

    pub fn width(&self) -> usize {
        self.width
    }

    pub fn height(&self) -> usize {
        self.height
    }

    pub fn format(&self) -> PixelFormat {
        self.format
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    pub fn view(&self) -> ImageView<'_> {
        ImageView {
            width: self.width,
            height: self.height,
            row_bytes: self.width * self.format.pixel_bytes(),
            format: self.format,
            bytes: &self.bytes,
        }
    }
}
