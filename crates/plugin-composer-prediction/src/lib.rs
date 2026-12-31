//! Built-in next-user-message composer predictions. No candidate is submitted or persisted.
mod prediction;
mod service;
pub use service::{
    composer_prediction_plugin, AgentComposerPrediction, AgentComposerPredictionRequest,
    ComposerPredictionPort, ComposerPredictionService, COMPOSER_PREDICTION_PLUGIN,
    DEFAULT_PREDICTION_TIMEOUT_MS,
};
