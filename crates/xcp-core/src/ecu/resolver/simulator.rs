//! Pointer traversal through a dedicated, immutable XCP simulator session.
//! The fixture defines its own identity and relocation. Never use these
//! synthetic credentials to authorize access to an external ECU.

use super::{
    resolve, EcuIdentity, MemoryReader, MemoryRegion, PathStep, ResolveError, ResolvedAddress,
    RootLocation, RuntimeMapping, TargetInfo, TypedVariable, MAX_MEMORY_REGIONS,
};
use crate::session::{SessionActor, SessionError, SessionHandle};
use crate::xcp::{CanIds, SimulatedSlave, SimulatedTransport, XcpMaster};
use std::time::{Duration, Instant};

/// No handle escapes, so writes or reconnects cannot interleave with a chain.
pub struct SimulatedResolver {
    actor: SessionActor,
    mapping: RuntimeMapping,
    regions: Vec<MemoryRegion>,
    version: u64,
}

#[derive(Debug, thiserror::Error)]
pub enum SimulationError {
    #[error(transparent)]
    Resolution(#[from] ResolveError),
    #[error(transparent)]
    Session(#[from] SessionError),
    #[error("pointer resolution deadline exceeded")]
    Deadline,
}

impl SimulatedResolver {
    /// Supply a distinct session generation for each new fixture instance.
    pub fn connect(
        mut slave: SimulatedSlave,
        mapping: RuntimeMapping,
        regions: &[MemoryRegion],
    ) -> Result<Self, SimulationError> {
        if regions.is_empty() || regions.len() > MAX_MEMORY_REGIONS {
            return Err(ResolveError::LimitExceeded.into());
        }
        // XCP SET_MTA uses a 32-bit address even for 64-bit pointer values.
        for region in regions.iter().chain([&mapping.runtime_region]) {
            let valid = region.end().is_some_and(|end| end <= u32::MAX as u64)
                && slave
                    .inspect(region.start as u32, region.length as usize)
                    .is_some();
            if !valid {
                return Err(ResolveError::InvalidMapping.into());
            }
        }
        slave.set_writable(false);
        let ids = CanIds::default();
        let transport = SimulatedTransport::new(slave, ids);
        let actor = SessionActor::spawn(XcpMaster::new(transport, ids));
        actor.handle().connect()?;
        Ok(Self {
            actor,
            mapping,
            regions: regions.to_vec(),
            version: 0,
        })
    }

    /// Re-read all pointer hops under one time budget. No leaf value is read.
    pub fn resolve(
        &mut self,
        variable: &TypedVariable,
        target: &TargetInfo,
        path: &[PathStep<'_>],
        timeout: Duration,
    ) -> Result<ResolvedAddress, SimulationError> {
        let deadline = Instant::now()
            .checked_add(timeout)
            .ok_or(SimulationError::Deadline)?;
        self.version = self
            .version
            .checked_add(1)
            .ok_or(ResolveError::LimitExceeded)?;
        let mut reader = Reader {
            handle: self.actor.handle(),
            identity: self.mapping.identity,
            deadline,
            failure: None,
        };
        let result = resolve(
            &mut reader,
            variable,
            target,
            RootLocation::Mapped(&self.mapping),
            path,
            &self.regions,
            self.version,
        );
        if let Some(error) = reader.failure {
            return Err(error);
        }
        if Instant::now() >= deadline {
            return Err(SimulationError::Deadline);
        }
        Ok(result?)
    }
}

struct Reader {
    handle: SessionHandle,
    identity: EcuIdentity,
    deadline: Instant,
    failure: Option<SimulationError>,
}

impl MemoryReader for Reader {
    type Error = ();

    fn current_identity(&self) -> Result<EcuIdentity, ()> {
        Ok(self.identity)
    }

    fn read_exact(&mut self, address: u64, buffer: &mut [u8]) -> Result<(), ()> {
        let remaining = self.deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            self.failure = Some(SimulationError::Deadline);
            return Err(());
        }
        let address = u32::try_from(address).map_err(|_| ())?;
        let bytes = self
            .handle
            .clone()
            .with_timeout(remaining)
            .read(address, buffer.len())
            .map_err(|err| {
                self.failure = Some(err.into());
            })?;
        if bytes.len() != buffer.len() {
            return Err(());
        }
        buffer.copy_from_slice(&bytes);
        Ok(())
    }
}
