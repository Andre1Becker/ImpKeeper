//! The product API's contract-version-32 recommendation preview (ADR 0215):
//! the accepted D11 per-task advisory recommendation over the unchanged
//! ranking. The source holds no provider client, clock, audit or storage
//! handle; it maps one bounded preview request and returns the validated
//! record, making no provider call and writing nothing.

use impkeeper_core::adaptive_routing::TaskAdvisoryRecommendation;
use impkeeper_providers::adaptive_recommendation::preview_product_recommendation;
use impkeeper_security::product_api::{
    ProductRecommendationError, ProductRecommendationPreviewRequest, ProductRecommendationSource,
};

/// Recommendation preview source of the served product API. Stateless: the
/// route supplies the capture time and the request is caller-supplied.
pub struct ApiRecommendation;

impl ApiRecommendation {
    pub fn new() -> Self {
        Self
    }
}

impl Default for ApiRecommendation {
    fn default() -> Self {
        Self::new()
    }
}

impl ProductRecommendationSource for ApiRecommendation {
    fn preview(
        &self,
        request: &ProductRecommendationPreviewRequest,
        captured_at: i64,
    ) -> Result<TaskAdvisoryRecommendation, ProductRecommendationError> {
        preview_product_recommendation(request, captured_at)
            .map_err(|_| ProductRecommendationError::Refused)
    }
}
