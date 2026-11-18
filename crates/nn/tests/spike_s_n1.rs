#![cfg(feature = "spike")]

mod support;

use std::collections::HashMap;
use std::time::Instant;

use craft_nn::{LoadSpec, LoadedModel, ModelId, ModelStore, Shape, StoreLimits, Tensor, TractBackend};
use serde_json::{Value, json};
use support::fixtures::{Fixture, Scale, fixtures, max_abs_error};

const RUNS: usize = 5;

struct Outcome {
    ok: bool,
    max_abs_err: Option<f32>,
    load_ms: Option<f64>,
    infer_ms: Option<f64>,
    error: Option<String>,
}

impl Outcome {
    fn failed(error: String) -> Self {
        Outcome { ok: false, max_abs_err: None, load_ms: None, infer_ms: None, error: Some(error) }
    }

    fn json(&self) -> Value {
        json!({"ok": self.ok, "max_abs_err": self.max_abs_err, "load_ms": self.load_ms, "infer_ms": self.infer_ms, "error": self.error})
    }
}

fn ms(start: Instant) -> f64 {
    start.elapsed().as_secs_f64() * 1000.0
}

fn median_ms(mut run: impl FnMut() -> Result<Vec<Tensor>, String>) -> Result<(f64, Vec<Tensor>), String> {
    let mut out = run()?;
    let mut times = Vec::with_capacity(RUNS);
    for _ in 0..RUNS {
        let start = Instant::now();
        out = run()?;
        times.push(ms(start));
    }
    times.sort_by(f64::total_cmp);
    Ok((times[RUNS / 2], out))
}

fn judge(fixture: &Fixture, load_ms: f64, timed: Result<(f64, Vec<Tensor>), String>) -> Outcome {
    let (infer_ms, out) = match timed {
        Ok(timed) => timed,
        Err(e) => return Outcome { load_ms: Some(load_ms), ..Outcome::failed(e) },
    };
    let shapes_match = out.len() == fixture.expected.len() && out.iter().zip(&fixture.expected).all(|(a, e)| a.shape() == e.shape());
    let err = out.iter().zip(&fixture.expected).map(|(a, e)| max_abs_error(a, e)).fold(0.0, f32::max);
    let ok = shapes_match && err < fixture.tolerance;
    let error = (!shapes_match).then(|| "output shape differs from the reference".to_string());
    Outcome { ok, max_abs_err: Some(err), load_ms: Some(load_ms), infer_ms: Some(infer_ms), error }
}

fn run_tract(store: &ModelStore, fixture: &Fixture) -> Outcome {
    let segment = match store.install_from(&mut &fixture.onnx[..], &ModelId::of(&fixture.onnx)).and_then(|id| store.map(&id)) {
        Ok(segment) => segment,
        Err(e) => return Outcome::failed(e.to_string()),
    };
    let start = Instant::now();
    let model = match LoadedModel::load(&TractBackend, segment, &LoadSpec::default()) {
        Ok(model) => model,
        Err(e) => return Outcome::failed(e.to_string()),
    };
    let load_ms = ms(start);
    let views: Vec<_> = fixture.inputs.iter().map(Tensor::view).collect();
    judge(fixture, load_ms, median_ms(|| model.infer(&views).map_err(|e| e.to_string())))
}

fn run_candle(dir: &std::path::Path, fixture: &Fixture) -> Outcome {
    let path = dir.join(format!("{}.onnx", fixture.name));
    if let Err(e) = std::fs::write(&path, &fixture.onnx) {
        return Outcome::failed(e.to_string());
    }
    let start = Instant::now();
    let model = match candle_onnx::read_file(&path) {
        Ok(model) => model,
        Err(e) => return Outcome::failed(e.to_string()),
    };
    let load_ms = ms(start);
    let Some(graph) = model.graph.as_ref() else {
        return Outcome::failed("model has no graph".to_string());
    };
    let device = candle_core::Device::Cpu;
    let run = || -> Result<Vec<Tensor>, String> {
        let mut inputs = HashMap::new();
        for (info, tensor) in graph.input.iter().zip(&fixture.inputs) {
            let value = candle_core::Tensor::from_vec(tensor.to_f32(), tensor.shape().dims(), &device).map_err(|e| e.to_string())?;
            inputs.insert(info.name.clone(), value);
        }
        let mut outputs =
            candle_onnx::simple_eval(&model, inputs).map_err(|e| e.to_string().split(" for op ").next().unwrap_or_default().to_string())?;
        graph
            .output
            .iter()
            .map(|info| {
                let value = outputs.remove(&info.name).ok_or_else(|| format!("missing output {}", info.name))?;
                let values = value.flatten_all().and_then(|v| v.to_vec1::<f32>()).map_err(|e| e.to_string())?;
                Shape::new(value.dims()).and_then(|shape| Tensor::from_f32(shape, &values)).map_err(|e| e.to_string())
            })
            .collect()
    };
    judge(fixture, load_ms, median_ms(run))
}

fn total_if_all_ok(outcomes: &[&Outcome]) -> Option<f64> {
    outcomes.iter().map(|o| if o.ok { o.infer_ms } else { None }).sum()
}

#[test]
#[ignore]
fn s_n1_spike_writes_report() {
    let dir = tempfile::tempdir().unwrap();
    let store = ModelStore::open(dir.path(), StoreLimits::default()).unwrap();
    let mut models = Vec::new();
    let mut tract_all = Vec::new();
    let mut candle_all = Vec::new();
    for fixture in fixtures(Scale::Spike) {
        let tract = run_tract(&store, &fixture);
        let candle = run_candle(dir.path(), &fixture);
        let input_dims: Vec<_> = fixture.inputs.iter().map(|t| t.shape().dims().to_vec()).collect();
        models.push(json!({
            "name": fixture.name,
            "model_bytes": fixture.onnx.len(),
            "input_dims": input_dims,
            "tolerance": fixture.tolerance,
            "tract": tract.json(),
            "candle_onnx": candle.json(),
        }));
        tract_all.push(tract);
        candle_all.push(candle);
    }
    let tract_total = total_if_all_ok(&tract_all.iter().collect::<Vec<_>>());
    let candle_total = total_if_all_ok(&candle_all.iter().collect::<Vec<_>>());
    let choice = match (tract_total, candle_total) {
        (Some(t), Some(c)) if c < t => "candle-onnx",
        (Some(_), _) => "tract",
        (None, Some(_)) => "candle-onnx",
        (None, None) => "none",
    };
    let report = json!({
        "test": "TST-COM-s-n1",
        "profile": "test, deps opt-level 2",
        "runs": RUNS,
        "models": models,
        "tract_total_infer_ms": tract_total,
        "candle_onnx_total_infer_ms": candle_total,
        "choice": choice,
    });
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/spike-s-n1.json");
    std::fs::write(path, serde_json::to_string_pretty(&report).unwrap() + "\n").unwrap();
    let written: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    assert_eq!(written["models"].as_array().unwrap().len(), 5);
}
