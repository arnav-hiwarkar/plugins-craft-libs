use std::panic::{AssertUnwindSafe, catch_unwind};

use crate::error::NnError;
use crate::store::{ModelId, ModelSegment};
use crate::tensor::{DType, Shape, Tensor, TensorView};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BackendKind {
    Wgsl,
    Tract,
    CandleOnnx,
    Candle,
    CoreMl,
    Ort,
}

impl BackendKind {
    pub const ALL: [BackendKind; 6] =
        [BackendKind::Wgsl, BackendKind::Tract, BackendKind::CandleOnnx, BackendKind::Candle, BackendKind::CoreMl, BackendKind::Ort];

    pub fn name(self) -> &'static str {
        match self {
            BackendKind::Wgsl => "wgsl",
            BackendKind::Tract => "tract",
            BackendKind::CandleOnnx => "candle-onnx",
            BackendKind::Candle => "candle",
            BackendKind::CoreMl => "coreml",
            BackendKind::Ort => "ort",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        BackendKind::ALL.into_iter().find(|kind| kind.name() == name)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IoSpec {
    pub name: String,
    pub dtype: DType,
    pub dims: Vec<Option<usize>>,
}

impl IoSpec {
    fn accepts(&self, view: &TensorView<'_>) -> bool {
        let dims = view.shape().dims();
        view.dtype() == self.dtype && dims.len() == self.dims.len() && self.dims.iter().zip(dims).all(|(want, got)| want.is_none_or(|w| w == *got))
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LoadSpec {
    pub input_shapes: Vec<Shape>,
}

pub trait Backend: Send + Sync {
    fn kind(&self) -> BackendKind;
    fn load(&self, model: &[u8], spec: &LoadSpec) -> Result<Box<dyn Engine>, NnError>;
}

pub trait Engine: Send + Sync {
    fn inputs(&self) -> &[IoSpec];
    fn outputs(&self) -> &[IoSpec];
    fn run(&self, inputs: &[TensorView<'_>]) -> Result<Vec<Tensor>, NnError>;
}

pub struct LoadedModel {
    segment: ModelSegment,
    backend: BackendKind,
    engine: Box<dyn Engine>,
}

impl LoadedModel {
    pub fn load(backend: &dyn Backend, segment: ModelSegment, spec: &LoadSpec) -> Result<Self, NnError> {
        let engine = catch_unwind(AssertUnwindSafe(|| backend.load(segment.bytes(), spec))).map_err(|_| NnError::BackendPanicked)??;
        Ok(LoadedModel { segment, backend: backend.kind(), engine })
    }

    pub fn infer(&self, inputs: &[TensorView<'_>]) -> Result<Vec<Tensor>, NnError> {
        let specs = self.engine.inputs();
        if specs.len() != inputs.len() {
            return Err(NnError::InputCount { expected: specs.len(), actual: inputs.len() });
        }
        if let Some(index) = specs.iter().zip(inputs).position(|(spec, view)| !spec.accepts(view)) {
            return Err(NnError::InputMismatch { index });
        }
        catch_unwind(AssertUnwindSafe(|| self.engine.run(inputs))).map_err(|_| NnError::BackendPanicked)?
    }

    pub fn inputs(&self) -> &[IoSpec] {
        self.engine.inputs()
    }

    pub fn outputs(&self) -> &[IoSpec] {
        self.engine.outputs()
    }

    pub fn backend(&self) -> BackendKind {
        self.backend
    }

    pub fn id(&self) -> ModelId {
        self.segment.id()
    }
}

pub struct Backends(Vec<Box<dyn Backend>>);

impl Backends {
    pub fn new(list: Vec<Box<dyn Backend>>) -> Self {
        Backends(list)
    }

    pub fn select(&self, order: &[BackendKind]) -> Result<&dyn Backend, NnError> {
        order.iter().find_map(|kind| self.0.iter().find(|b| b.kind() == *kind)).map(|b| b.as_ref()).ok_or(NnError::NoBackend)
    }
}
