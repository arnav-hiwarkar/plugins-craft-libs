use std::sync::Arc;

use tract_onnx::prelude::{
    DatumType, Fact, Framework, InferenceFact, InferenceModelExt, IntoRunnable, TValue, TVec, Tensor as TractTensor, TypedFact, TypedModel,
    TypedRunnableModel,
};

use crate::backend::{Backend, BackendKind, Engine, IoSpec, LoadSpec};
use crate::error::NnError;
use crate::tensor::{DType, Shape, Tensor, TensorView};

pub struct TractBackend;

struct TractEngine {
    plan: Arc<TypedRunnableModel>,
    inputs: Vec<IoSpec>,
    outputs: Vec<IoSpec>,
}

fn backend_error(e: impl std::fmt::Display) -> NnError {
    NnError::Backend(e.to_string())
}

fn to_datum(dtype: DType) -> DatumType {
    match dtype {
        DType::F32 => DatumType::F32,
        DType::F16 => DatumType::F16,
        DType::U8 => DatumType::U8,
        DType::I32 => DatumType::I32,
        DType::I64 => DatumType::I64,
    }
}

fn from_datum(datum: DatumType) -> Result<DType, NnError> {
    match datum {
        DatumType::F32 => Ok(DType::F32),
        DatumType::F16 => Ok(DType::F16),
        DatumType::U8 => Ok(DType::U8),
        DatumType::I32 => Ok(DType::I32),
        DatumType::I64 => Ok(DType::I64),
        other => Err(NnError::Backend(format!("unsupported tensor type {other:?}"))),
    }
}

fn io_spec(name: &str, fact: &TypedFact) -> Result<IoSpec, NnError> {
    let dims = fact.shape.iter().map(|d| d.as_i64().and_then(|v| usize::try_from(v).ok())).collect();
    Ok(IoSpec { name: name.to_string(), dtype: from_datum(fact.datum_type)?, dims })
}

fn io_specs(model: &TypedModel, inputs: bool) -> Result<Vec<IoSpec>, NnError> {
    let outlets = if inputs { model.input_outlets() } else { model.output_outlets() }.map_err(backend_error)?;
    outlets
        .iter()
        .map(|outlet| {
            let name = model.outlet_label(*outlet).unwrap_or(&model.node(outlet.node).name);
            io_spec(name, model.outlet_fact(*outlet).map_err(backend_error)?)
        })
        .collect()
}

impl Backend for TractBackend {
    fn kind(&self) -> BackendKind {
        BackendKind::Tract
    }

    fn load(&self, model: &[u8], spec: &LoadSpec) -> Result<Box<dyn Engine>, NnError> {
        let mut inference = tract_onnx::onnx().model_for_read(&mut &model[..]).map_err(backend_error)?;
        if spec.input_shapes.len() > inference.inputs.len() {
            return Err(NnError::InputCount { expected: inference.inputs.len(), actual: spec.input_shapes.len() });
        }
        for (index, shape) in spec.input_shapes.iter().enumerate() {
            let datum = inference.input_fact(index).map_err(backend_error)?.datum_type().unwrap_or(DatumType::F32);
            inference = inference.with_input_fact(index, InferenceFact::dt_shape(datum, shape.dims().iter().copied())).map_err(backend_error)?;
        }
        let typed = inference.into_optimized().map_err(backend_error)?;
        let inputs = io_specs(&typed, true)?;
        let outputs = io_specs(&typed, false)?;
        let plan = typed.into_runnable().map_err(backend_error)?;
        Ok(Box::new(TractEngine { plan, inputs, outputs }))
    }
}

impl Engine for TractEngine {
    fn inputs(&self) -> &[IoSpec] {
        &self.inputs
    }

    fn outputs(&self) -> &[IoSpec] {
        &self.outputs
    }

    fn run(&self, inputs: &[TensorView<'_>]) -> Result<Vec<Tensor>, NnError> {
        let mut values = TVec::<TValue>::new();
        for view in inputs {
            let mut tensor = TractTensor::zero_dt(to_datum(view.dtype()), view.shape().dims()).map_err(backend_error)?;
            tensor.as_bytes_mut().copy_from_slice(view.bytes());
            values.push(tensor.into());
        }
        let results = self.plan.run(values).map_err(backend_error)?;
        results.iter().map(|value| Tensor::new(from_datum(value.datum_type())?, Shape::new(value.shape())?, value.as_bytes().to_vec())).collect()
    }
}
