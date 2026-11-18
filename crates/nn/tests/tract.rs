mod support;

use craft_nn::{BackendKind, Backends, LoadSpec, LoadedModel, ModelId, ModelStore, NnError, Shape, StoreLimits, Tensor, TractBackend};
use support::fixtures::{Scale, fixtures, max_abs_error};
use support::onnx::Graph;

fn load(store: &ModelStore, onnx: &[u8]) -> Result<LoadedModel, NnError> {
    let id = store.install_from(&mut &onnx[..], &ModelId::of(onnx))?;
    LoadedModel::load(&TractBackend, store.map(&id)?, &LoadSpec::default())
}

fn store() -> (tempfile::TempDir, ModelStore) {
    let dir = tempfile::tempdir().unwrap();
    let store = ModelStore::open(dir.path(), StoreLimits::default()).unwrap();
    (dir, store)
}

fn tensor(dims: &[usize], values: &[f32]) -> Tensor {
    Tensor::from_f32(Shape::new(dims).unwrap(), values).unwrap()
}

#[test]
fn tract_add_relu_literal() {
    let mut g = Graph::default();
    g.input("x", &[4]);
    g.init_f32("c", &[4], &[1.0; 4]);
    g.node("Add", &["x", "c"], &["s"], vec![]);
    g.node("Relu", &["s"], &["y"], vec![]);
    g.output("y", &[4]);
    let (_dir, store) = store();
    let model = load(&store, &g.model()).unwrap();
    let out = model.infer(&[tensor(&[4], &[-2.0, -0.5, 0.5, 2.0]).view()]).unwrap();
    assert_eq!(out[0].to_f32(), [0.0, 0.5, 1.5, 3.0]);
    assert_eq!(model.backend(), BackendKind::Tract);
}

#[test]
fn tract_backend_matches_reference_outputs_within_tolerance() {
    let (_dir, store) = store();
    let all = fixtures(Scale::Test);
    assert_eq!(all.iter().map(|f| f.name).collect::<Vec<_>>(), ["upscale2x", "denoise", "depth", "matting", "stems"]);
    for fixture in &all {
        let model = load(&store, &fixture.onnx).unwrap();
        let views: Vec<_> = fixture.inputs.iter().map(Tensor::view).collect();
        let out = model.infer(&views).unwrap();
        assert_eq!(out.len(), fixture.expected.len(), "{}", fixture.name);
        for (actual, expected) in out.iter().zip(&fixture.expected) {
            assert_eq!(actual.shape(), expected.shape(), "{}", fixture.name);
            let err = max_abs_error(actual, expected);
            assert!(err < fixture.tolerance, "{}: max abs error {err}", fixture.name);
        }
    }
}

#[test]
fn tract_refuses_wrong_input_shape() {
    let (_dir, store) = store();
    let denoise = fixtures(Scale::Test).into_iter().nth(1).unwrap();
    let model = load(&store, &denoise.onnx).unwrap();
    let wrong = tensor(&[1, 3, 4, 4], &[0.0; 48]);
    assert!(matches!(model.infer(&[wrong.view()]), Err(NnError::InputMismatch { index: 0 })));
}

#[test]
fn infer_refuses_wrong_input_count() {
    let (_dir, store) = store();
    let matting = fixtures(Scale::Test).into_iter().nth(3).unwrap();
    let model = load(&store, &matting.onnx).unwrap();
    let err = model.infer(&[matting.inputs[0].view()]).unwrap_err();
    assert!(matches!(err, NnError::InputCount { expected: 2, actual: 1 }), "{err:?}");
}

#[test]
fn tract_refuses_garbage_model() {
    let (_dir, store) = store();
    assert!(matches!(load(&store, b"not onnx"), Err(NnError::Backend(_))));
}

#[test]
fn backends_select_first_registered_in_manifest_order() {
    let backends = Backends::new(vec![Box::new(TractBackend)]);
    assert_eq!(backends.select(&[BackendKind::Wgsl, BackendKind::Tract]).unwrap().kind(), BackendKind::Tract);
    assert!(matches!(backends.select(&[BackendKind::CoreMl]), Err(NnError::NoBackend)));
}

#[test]
fn backend_kind_names_round_trip() {
    let names: Vec<_> = BackendKind::ALL.iter().map(|k| k.name()).collect();
    assert_eq!(names, ["wgsl", "tract", "candle-onnx", "candle", "coreml", "ort"]);
    for kind in BackendKind::ALL {
        assert_eq!(BackendKind::parse(kind.name()), Some(kind));
    }
    assert_eq!(BackendKind::parse("cloud"), None);
}

#[test]
fn craft_nn_never_depends_on_craft_ai() {
    assert!(!include_str!("../Cargo.toml").contains("craft-ai"));
}
