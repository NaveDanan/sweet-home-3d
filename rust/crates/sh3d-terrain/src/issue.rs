use serde::{Deserialize, Serialize};
use sh3d_core::ObjectId;
use sh3d_core::terrain::PlanPoint;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Severity {
    Warning,
    /// Blocks the affected surface; callers keep their last valid result.
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum IssueCode {
    NonFinite,
    DuplicatePoint,
    ConflictingElevation,
    CrossingConstraints,
    DegenerateGeometry,
    SelfIntersection,
    MissingElevation,
    InsufficientCoverage,
    OutsideGradeLimit,
    OutsideCoverage,
    IncompatibleConstraints,
    UnsupportedEntity,
    ParseError,
    Cancelled,
}

/// A located, explained problem with terrain source data or controls.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TerrainIssue {
    pub severity: Severity,
    pub code: IssueCode,
    pub message: String,
    /// The offending objects, sorted so reports are deterministic.
    pub objects: Vec<ObjectId>,
    pub location: Option<PlanPoint>,
}

impl TerrainIssue {
    pub fn error(code: IssueCode, message: impl Into<String>) -> Self {
        Self {
            severity: Severity::Error,
            code,
            message: message.into(),
            objects: Vec::new(),
            location: None,
        }
    }
    pub fn warning(code: IssueCode, message: impl Into<String>) -> Self {
        Self {
            severity: Severity::Warning,
            ..Self::error(code, message)
        }
    }
    pub fn with_objects(mut self, objects: impl IntoIterator<Item = ObjectId>) -> Self {
        self.objects.extend(objects);
        self.objects.sort();
        self.objects.dedup();
        self
    }
    pub fn at(mut self, location: PlanPoint) -> Self {
        self.location = Some(location);
        self
    }
    pub fn is_error(&self) -> bool {
        self.severity == Severity::Error
    }
}

pub(crate) fn sort_issues(issues: &mut Vec<TerrainIssue>) {
    issues.sort_by(|a, b| {
        b.severity
            .cmp(&a.severity)
            .then(a.code.cmp(&b.code))
            .then(a.objects.cmp(&b.objects))
            .then(a.message.cmp(&b.message))
    });
    issues.dedup();
}
