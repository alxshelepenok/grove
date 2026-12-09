use crate::transaction::{
    CandidateValidationStrategy, DefaultCandidateValidationStrategy, TransactionFailure,
    ValidationContext,
};
use crate::validator_result::validation_data;
use crate::validators::validate_candidate;

impl CandidateValidationStrategy for DefaultCandidateValidationStrategy {
    fn validate(&self, context: &ValidationContext<'_>) -> Result<(), TransactionFailure> {
        validate_candidate(context).map_err(|failure| {
            if failure.results.is_empty() {
                TransactionFailure::new(failure.diagnostic)
            } else {
                TransactionFailure::with_data(failure.diagnostic, validation_data(&failure.results))
            }
        })
    }
}
