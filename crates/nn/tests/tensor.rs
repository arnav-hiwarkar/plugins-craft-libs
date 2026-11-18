use craft_nn::{DType, ImageLayout, ImageView, NnError, Order, PixelFormat, Shape, Tensor, TensorView};

#[test]
fn tensor_view_rejects_length_mismatch() {
    let shape = Shape::new(&[1, 2]).unwrap();
    let err = TensorView::new(DType::F32, shape, &[0u8; 7]).unwrap_err();
    assert!(matches!(err, NnError::LengthMismatch { expected: 8, actual: 7 }), "{err:?}");
}

#[test]
fn shape_rejects_overflow_and_rank() {
    assert!(matches!(Shape::new(&[1 << 20, 1 << 20]), Err(NnError::TooManyElements)));
    assert!(matches!(Shape::new(&[usize::MAX, 2]), Err(NnError::TooManyElements)));
    assert!(matches!(Shape::new(&[1; 9]), Err(NnError::Rank(9))));
}

#[test]
fn image_view_is_zero_copy_nhwc() {
    let pixels = [7u8; 16];
    let image = ImageView::new(2, 2, 8, PixelFormat::Rgba8, &pixels).unwrap();
    let view = TensorView::from_image(&image).unwrap();
    assert_eq!(view.shape().dims(), [1, 2, 2, 4]);
    assert_eq!(view.dtype(), DType::U8);
    assert_eq!(view.bytes().as_ptr(), pixels.as_ptr());

    let padded = [7u8; 20];
    let strided = ImageView::new(2, 2, 12, PixelFormat::Rgba8, &padded).unwrap();
    assert!(matches!(TensorView::from_image(&strided), Err(NnError::NotContiguous)));
}

#[test]
fn from_image_nchw_normalizes() {
    let pixels = [255u8, 0, 0, 255, 0, 128, 255, 255];
    let image = ImageView::new(2, 1, 8, PixelFormat::Rgba8, &pixels).unwrap();
    let tensor = Tensor::from_image(&image, &ImageLayout::unit(Order::Nchw, 3)).unwrap();
    assert_eq!(tensor.shape().dims(), [1, 3, 1, 2]);
    assert_eq!(tensor.to_f32(), [1.0, 0.0, 0.0, 128.0 / 255.0, 0.0, 1.0]);
}

#[test]
fn to_image_round_trips_rgba8() {
    let pixels = [255u8, 0, 0, 255, 0, 128, 255, 255];
    let image = ImageView::new(2, 1, 8, PixelFormat::Rgba8, &pixels).unwrap();
    let layout = ImageLayout::unit(Order::Nhwc, 4);
    let tensor = Tensor::from_image(&image, &layout).unwrap();
    let back = tensor.to_image(&layout, PixelFormat::Rgba8).unwrap();
    assert_eq!(back.bytes(), pixels);
}

#[test]
fn rgba16f_view_is_f16() {
    let one = half::f16::from_f32(1.0).to_ne_bytes();
    let pixels: Vec<u8> = one.iter().copied().cycle().take(8).collect();
    let image = ImageView::new(1, 1, 8, PixelFormat::Rgba16F, &pixels).unwrap();
    let view = TensorView::from_image(&image).unwrap();
    assert_eq!(view.dtype(), DType::F16);
    assert_eq!(view.to_tensor().to_f32(), [1.0; 4]);
}
