//! A job in an image of its own, on the machine that does it. GitHub's runner is two programs, a listener that takes
//! the job and a worker that does it; for such a job SuperCI is the listener (see `superci_core::listener`), so the
//! image can be made between the two:
//!
//! 1. the job is taken, and asked of its control plane (`take`);
//! 2. its image's file is read and the image is there, or its lines are run (`lines`, `copy`);
//! 3. GitHub's worker is given the job over its pipe (`worker`), kept alive and told of a cancel (`keep`).
//!
//! On a person's own computer superci-host does the first in the job's own process, has the lines run in a VM that no
//! job runs in, and hands the taken job to a VM started from what they made. In a cloud all of it is on the job's one
//! machine. A job of GitLab's goes the same way, GitLab's own runner in the worker's place (`gitlab`).
pub mod cloud;
pub mod container;
pub mod copy;
mod faults;
pub mod gitlab;
pub mod hand;
pub mod image;
pub mod installed;
pub mod keep;
pub mod lines;
pub mod local;
pub mod machine;
pub mod net;
pub mod report;
pub mod services;
#[cfg(unix)]
pub mod shell;
pub mod serve;
pub mod step;
pub mod take;
pub mod time;
pub mod tree;
pub mod vm;
pub mod worker;
