//! superci-core: the runtime-neutral core of a SuperCI plane. A control plane lives in the user's own cloud account
//! (a Cloudflare Worker and Durable Object, or AWS Lambda), creates its own GitHub App, and runs GitHub Actions jobs
//! on machines in connected clouds. Runtimes provide HTTP, storage, time and a timer (`io`); everything else is here.
#![recursion_limit = "256"]
pub mod archs;
pub mod aws;
pub mod cache;
pub mod catalog;
pub mod estimate;
pub use superci_providers as providers_file;
pub mod crypto;
pub mod docker;
pub mod dockerfile;
pub mod git;
pub mod github;
pub mod gitlab;
pub mod gitlab_job;
pub mod history;
pub mod hosts;
pub mod images;
pub mod job_image;
pub mod all_images;
pub mod kept_images;
pub mod snapshots;
pub mod listener;
pub mod ours;
pub mod layers;
pub mod plane;
pub mod io;
pub mod icons;
pub mod page;
pub mod people;
pub mod permissions;
pub mod spec;
pub mod workflow;
pub mod xcodes;
pub mod expression;
pub mod filter;
pub mod records;
pub mod route;
pub mod route_lines;
pub mod rules;
pub mod runner_service;
pub mod sandboxes;
pub mod secrets;
pub mod settings;
pub mod vendors;
pub mod ways;
