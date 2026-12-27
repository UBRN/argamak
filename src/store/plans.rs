//! Plans that wait for a person. They are short lived, so one copy is enough, and they are private,
//! because a plan names the unit it is for. What a plan says is checked again before it is applied.

use super::snapshots::is_name;
use super::{Plan, Store, StoreError, disk};
use crate::common::read_own;
use std::io::ErrorKind;
use std::path::PathBuf;

const SUFFIX: &str = ".plan";

impl Store {
    fn plan_file(&self, name: &str) -> Result<(PathBuf, String), StoreError> {
        match is_name(name) {
            true => Ok((self.dirs[0].join("plans"), format!("{name}{SUFFIX}"))),
            false => Err(StoreError::BadName),
        }
    }

    /// Keeps a plan as `wanted`, or with a number behind it when that name is taken. Gives the name.
    pub fn save_plan(&mut self, wanted: &str, plan: &Plan) -> Result<String, StoreError> {
        let mut name = wanted.to_owned();
        let mut number = 1_u32;
        let (dir, file) = loop {
            let (dir, file) = self.plan_file(&name)?;
            if !dir.join(&file).exists() {
                break (dir, file);
            }
            number = number.saturating_add(1);
            name = format!("{wanted}-{number}");
        };
        disk::directory(&dir)?;
        let bytes = serde_json::to_vec(plan).map_err(|_| StoreError::Encode)?;
        disk::write_new(&dir, &file, &bytes)?;
        Ok(name)
    }

    pub fn load_plan(&self, name: &str) -> Result<Plan, StoreError> {
        let (dir, file) = self.plan_file(name)?;
        let path = dir.join(file);
        let bytes = read_own(&path).map_err(|error| match error.kind() {
            ErrorKind::NotFound => StoreError::NoPlan(name.into()),
            _ => disk::failed("read", &path)(error),
        })?;
        // The parser's message is dropped on purpose: it can quote identity data.
        serde_json::from_slice(&bytes).map_err(|_| StoreError::DamagedPlan(name.into()))
    }
}
