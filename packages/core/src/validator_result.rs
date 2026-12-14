use crate::command_result::CommandValue;
use crate::validators::{ValidatorFinding, ValidatorResult, ValidatorStatus};

fn status_name(status: ValidatorStatus) -> &'static str {
    match status {
        ValidatorStatus::Allow => "allow",
        ValidatorStatus::Deny => "deny",
        ValidatorStatus::Error => "error",
    }
}

fn finding_value(finding: &ValidatorFinding) -> CommandValue {
    let mut entries = vec![(
        "issue".to_string(),
        CommandValue::String(finding.issue.clone()),
    )];
    if !finding.details.is_empty() {
        entries.push((
            "details".to_string(),
            CommandValue::Dictionary(
                finding
                    .details
                    .iter()
                    .map(|(key, value)| (key.clone(), CommandValue::String(value.clone())))
                    .collect(),
            ),
        ));
    }
    CommandValue::Dictionary(entries)
}

fn validator_value(result: &ValidatorResult) -> CommandValue {
    CommandValue::Dictionary(vec![
        (
            "name".to_string(),
            CommandValue::String(result.name.clone()),
        ),
        (
            "status".to_string(),
            CommandValue::String(status_name(result.status).to_string()),
        ),
        (
            "details".to_string(),
            CommandValue::List(result.details.iter().map(finding_value).collect()),
        ),
    ])
}

pub(crate) fn validation_data(results: &[ValidatorResult]) -> CommandValue {
    CommandValue::dictionary(vec![(
        "validators".to_string(),
        CommandValue::List(results.iter().map(validator_value).collect()),
    )])
}
