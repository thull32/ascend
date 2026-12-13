/// Why a transition was refused.
#[derive(Debug, PartialEq, Eq)]
pub struct TransitionError {
    pub action: &'static str,
    pub state: &'static str,
}

/// Each state carries exactly the data that is true in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JobState {
    Queued,
    Running { worker: String, started_at: u64 },
    Succeeded { worker: String, finished_at: u64 },
    Failed { worker: String, error: String },
}

impl JobState {
    fn name(&self) -> &'static str {
        match self {
            JobState::Queued => "queued",
            JobState::Running { .. } => "running",
            JobState::Succeeded { .. } => "succeeded",
            JobState::Failed { .. } => "failed",
        }
    }
}

#[derive(Debug)]
pub struct Job {
    id: u64,
    state: JobState,
}

impl Job {
    pub fn new(id: u64) -> Self {
        Job {
            id,
            state: JobState::Queued,
        }
    }

    pub fn id(&self) -> u64 {
        self.id
    }

    pub fn state(&self) -> &JobState {
        &self.state
    }

    fn refuse(&self, action: &'static str) -> TransitionError {
        TransitionError {
            action,
            state: self.state.name(),
        }
    }

    pub fn start(&mut self, worker: &str, at: u64) -> Result<(), TransitionError> {
        let JobState::Queued = self.state else {
            return Err(self.refuse("start"));
        };
        self.state = JobState::Running {
            worker: worker.to_string(),
            started_at: at,
        };
        Ok(())
    }

    pub fn succeed(&mut self, at: u64) -> Result<(), TransitionError> {
        let JobState::Running { worker, .. } = &self.state else {
            return Err(self.refuse("succeed"));
        };
        self.state = JobState::Succeeded {
            worker: worker.clone(),
            finished_at: at,
        };
        Ok(())
    }

    pub fn fail(&mut self, error: &str) -> Result<(), TransitionError> {
        let JobState::Running { worker, .. } = &self.state else {
            return Err(self.refuse("fail"));
        };
        self.state = JobState::Failed {
            worker: worker.clone(),
            error: error.to_string(),
        };
        Ok(())
    }

    pub fn retry(&mut self) -> Result<(), TransitionError> {
        let JobState::Failed { .. } = self.state else {
            return Err(self.refuse("retry"));
        };
        self.state = JobState::Queued;
        Ok(())
    }
}
