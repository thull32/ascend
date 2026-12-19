//! Application services. Each service owns one bounded context, takes a
//! `DatabaseConnection` (cheap to clone; it's a pool handle) and returns
//! domain types. No HTTP, no global state.
pub mod activity;
pub mod admin;
pub mod audio;
pub mod building;
pub mod comments;
pub mod daily;
pub mod digest;
pub mod electives;
pub mod funnel;
pub mod grading;
pub mod interviews;
pub mod practice;
pub mod programs;
pub mod progress;
pub mod push;
pub mod quiz;
pub mod rate_limit;
pub mod reading;
pub mod reference;
pub mod reports;
pub mod retention;
pub mod review;
pub mod roadmap;
pub mod submissions;

pub use admin::AdminService;
pub use comments::CommentService;
pub use interviews::InterviewService;
pub use progress::ProgressService;
pub use quiz::QuizService;
pub use rate_limit::SharedLimiter;
pub use reports::ReportService;
pub use review::ReviewService;
pub use roadmap::RoadmapService;
pub use submissions::SubmissionService;
