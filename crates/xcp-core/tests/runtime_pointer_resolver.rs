//! Synthetic ECU fixtures for mock memory and serialized XCP simulator reads.

use std::collections::BTreeMap;

use xcp_core::ecu::resolver::{
    resolve, EcuIdentity, MemoryReader, PathStep, ResolveError, RootLocation,
    RuntimeMapping, MAX_MEMORY_REGIONS, MAX_PATH_STEPS, MAX_POINTER_HOPS,
};
use xcp_core::metadata::{
    AddressProvenance, TargetEndian, TargetInfo, TypeKind, TypedVariable,
};

#[derive(Default)]
struct MockMemory {
    identity: Option<EcuIdentity>,
    flip_identity_on_read: Option<EcuIdentity>,
    memory: BTreeMap<u64, u8>,
    reads: usize,
}

impl MockMemory {
    fn new(identity: EcuIdentity) -> Self {
        Self {
            identity: Some(identity),
            ..Self::default()
        }
    }

    fn put_pointer(&mut self, address: u64, value: u64, width: u8, endian: TargetEndian) {
        let bytes = match endian {
            TargetEndian::Little => value.to_le_bytes(),
            TargetEndian::Big => value.to_be_bytes(),
        };
        let slice = match endian {
            TargetEndian::Little => &bytes[..usize::from(width)],
            TargetEndian::Big => &bytes[8 - usize::from(width)..],
        };
        for (index, value) in slice.iter().enumerate() {
            self.memory.insert(address + index as u64, *value);
        }
    }
}

impl MemoryReader for MockMemory {
    type Error = ();

    fn current_identity(&self) -> Result<EcuIdentity, Self::Error> {
        self.identity.ok_or(())
    }

    fn read_exact(&mut self, address: u64, buffer: &mut [u8]) -> Result<(), Self::Error> {
        self.reads += 1;
        for (index, byte) in buffer.iter_mut().enumerate() {
            *byte = *self.memory.get(&(address + index as u64)).ok_or(())?;
        }
        if let Some(new_identity) = self.flip_identity_on_read.take() {
            self.identity = Some(new_identity);
        }
        Ok(())
    }
}

#[path = "fixtures/pointer.rs"]
mod fixture;
use fixture::*;

fn solve<'a>(
    reader: &mut MockMemory,
    variable: &TypedVariable,
    target: &TargetInfo,
    mapping: &'a RuntimeMapping,
    path: &[PathStep<'a>],
) -> Result<xcp_core::ecu::resolver::ResolvedAddress, ResolveError> {
    resolve(
        reader,
        variable,
        target,
        RootLocation::Mapped(mapping),
        path,
        &[region(0x1000, 0x1000)],
        42,
    )
}

#[test]
fn resolves_nested_struct_member_chains_with_32_and_64_bit_endian_layouts() {
    for (width, endian) in [(4, TargetEndian::Little), (8, TargetEndian::Big)] {
        let image = target(width, endian);
        let mapping = mapping(width, endian);
        let var = variable(width);
        let node = node(width);
        let mut memory = MockMemory::new(identity());
        memory.put_pointer(0x1020, 0x1200, width, endian);
        memory.put_pointer(0x1200, 0x1300, width, endian);

        let path = [
            PathStep::Dereference { pointee: &node },
            PathStep::Member("next"),
            PathStep::Dereference { pointee: &node },
            PathStep::Member("value"),
        ];
        let result = solve(&mut memory, &var, &image, &mapping, &path).unwrap();
        assert_eq!(result.address, 0x1300 + u64::from(width));
        assert_eq!(result.byte_size, 4);
        assert_eq!(result.type_kind, TypeKind::UnsignedInteger);
        assert_eq!(result.source, AddressProvenance::LinkTime(0x120));
        assert_eq!(result.steps.len(), 4);
        assert_eq!(result.identity, identity());
        assert_eq!(result.observation_version, 42);
        assert!(result.identity_is_current(&memory));
        assert_eq!(memory.reads, 2);
    }
}

#[test]
fn refuses_unmapped_elf_address_without_any_ecu_read() {
    let mut memory = MockMemory::new(identity());
    let error = resolve(
        &mut memory,
        &variable(4),
        &target(4, TargetEndian::Little),
        RootLocation::Unmapped,
        &[],
        &[region(0x1000, 0x1000)],
        1,
    )
    .unwrap_err();
    assert_eq!(error, ResolveError::UnverifiedLinkTime);
    assert_eq!(memory.reads, 0);
}

#[test]
fn unsupported_runtime_locations_are_not_guessed() {
    for (location, expected) in [
        (AddressProvenance::RuntimeExpression, ResolveError::UnsupportedLocation),
        (AddressProvenance::Unavailable, ResolveError::UnavailableLocation),
    ] {
        let mut variable = variable(4);
        variable.address = location;
        let mut memory = MockMemory::new(identity());
        assert_eq!(
            solve(
                &mut memory,
                &variable,
                &target(4, TargetEndian::Little),
                &mapping(4, TargetEndian::Little),
                &[],
            )
            .unwrap_err(),
            expected
        );
        assert_eq!(memory.reads, 0);
    }
}

#[test]
fn null_and_out_of_region_pointers_fail_closed() {
    let node = node(4);
    let path = [PathStep::Dereference { pointee: &node }];
    let mut memory = MockMemory::new(identity());
    memory.put_pointer(0x1020, 0, 4, TargetEndian::Little);
    assert_eq!(
        solve(&mut memory, &variable(4), &target(4, TargetEndian::Little),
            &mapping(4, TargetEndian::Little), &path).unwrap_err(),
        ResolveError::NullPointer
    );

    memory.put_pointer(0x1020, 0x9000, 4, TargetEndian::Little);
    assert_eq!(
        solve(&mut memory, &variable(4), &target(4, TargetEndian::Little),
            &mapping(4, TargetEndian::Little), &path).unwrap_err(),
        ResolveError::OutOfRegion
    );
}

#[test]
fn detects_pointer_cycles_without_reusing_old_targets() {
    let node = node(4);
    let path = [
        PathStep::Dereference { pointee: &node },
        PathStep::Member("next"),
        PathStep::Dereference { pointee: &node },
        PathStep::Member("next"),
        PathStep::Dereference { pointee: &node },
    ];
    let mut memory = MockMemory::new(identity());
    memory.put_pointer(0x1020, 0x1200, 4, TargetEndian::Little);
    memory.put_pointer(0x1200, 0x1020, 4, TargetEndian::Little);
    assert_eq!(
        solve(&mut memory, &variable(4), &target(4, TargetEndian::Little),
            &mapping(4, TargetEndian::Little), &path).unwrap_err(),
        ResolveError::PointerCycle
    );
    assert_eq!(memory.reads, 2);
}

#[test]
fn stale_ecu_identity_is_rejected_before_and_after_each_read() {
    let node = node(4);
    let path = [PathStep::Dereference { pointee: &node }];
    let mut memory = MockMemory::new(identity());
    let mut newer = identity();
    newer.session_generation += 1;
    memory.identity = Some(newer);
    assert_eq!(
        solve(&mut memory, &variable(4), &target(4, TargetEndian::Little),
            &mapping(4, TargetEndian::Little), &path).unwrap_err(),
        ResolveError::StaleIdentity
    );
    assert_eq!(memory.reads, 0);

    memory.identity = Some(identity());
    memory.put_pointer(0x1020, 0x1200, 4, TargetEndian::Little);
    memory.flip_identity_on_read = Some(newer);
    assert_eq!(
        solve(&mut memory, &variable(4), &target(4, TargetEndian::Little),
            &mapping(4, TargetEndian::Little), &path).unwrap_err(),
        ResolveError::StaleIdentity
    );
    assert_eq!(memory.reads, 1);

    let mut stale_result_reader = MockMemory::new(newer);
    let observation = xcp_core::ecu::resolver::ResolvedAddress {
        address: 0x1200,
        byte_size: 4,
        type_kind: TypeKind::UnsignedInteger,
        source: AddressProvenance::LinkTime(0x120),
        steps: Vec::new(),
        identity: identity(),
        observed_at: std::time::SystemTime::now(),
        observation_version: 42,
    };
    assert!(!observation.identity_is_current(&stale_result_reader));
    stale_result_reader.identity = None;
    assert!(!observation.identity_is_current(&stale_result_reader));
}

#[test]
fn rejects_missing_memory_bad_offsets_and_target_width_overflow() {
    let node = node(4);
    let path = [PathStep::Dereference { pointee: &node }];
    let mut memory = MockMemory::new(identity());
    assert_eq!(
        solve(&mut memory, &variable(4), &target(4, TargetEndian::Little),
            &mapping(4, TargetEndian::Little), &path).unwrap_err(),
        ResolveError::MemoryFault
    );
    memory.put_pointer(0x1020, 0x1_0000_0000, 8, TargetEndian::Little);
    // The low 32 bits are zero on a 32-bit target, so this is NULL.
    assert_eq!(
        solve(&mut memory, &variable(4), &target(4, TargetEndian::Little),
            &mapping(4, TargetEndian::Little), &path).unwrap_err(),
        ResolveError::NullPointer
    );

    let mut bad_node = node.clone();
    bad_node.members[1].byte_offset = None;
    memory.put_pointer(0x1020, 0x1200, 4, TargetEndian::Little);
    assert_eq!(
        solve(&mut memory, &variable(4), &target(4, TargetEndian::Little),
            &mapping(4, TargetEndian::Little),
            &[PathStep::Dereference { pointee: &bad_node }, PathStep::Member("value")])
            .unwrap_err(),
        ResolveError::InvalidMember
    );
}

#[test]
fn rejects_mismatched_layout_or_pointee_metadata() {
    let mut memory = MockMemory::new(identity());
    let node = node(4);
    let wrong = descriptor("Other", TypeKind::Structure, 4);
    let path = [PathStep::Dereference { pointee: &wrong }];
    assert_eq!(
        solve(&mut memory, &variable(4), &target(4, TargetEndian::Little),
            &mapping(4, TargetEndian::Little), &path).unwrap_err(),
        ResolveError::TypeMismatch
    );
    assert_eq!(memory.reads, 0);
    assert!(solve(
        &mut memory, &variable(4), &target(8, TargetEndian::Little),
        &mapping(4, TargetEndian::Little), &[PathStep::Dereference { pointee: &node }]
    ).is_err());
    assert!(solve(
        &mut memory, &variable(4), &target(4, TargetEndian::Big),
        &mapping(4, TargetEndian::Little), &[PathStep::Dereference { pointee: &node }]
    ).is_err());
    assert_eq!(memory.reads, 0);
}

#[test]
fn rejects_root_objects_outside_verified_relocation_without_memory_reads() {
    let image = target(4, TargetEndian::Little);
    let map = mapping(4, TargetEndian::Little);
    let node = node(4);
    let path = [PathStep::Dereference { pointee: &node }];
    let mut memory = MockMemory::new(identity());

    // The approved read region is larger than the verified image mapping.
    // A root pointer starting at the last mapped byte must never be read.
    memory.put_pointer(0x10ff, 0x1200, 4, TargetEndian::Little);
    let mut straddling_root = variable(4);
    straddling_root.address = AddressProvenance::LinkTime(0x1ff);
    assert_eq!(
        resolve(
            &mut memory,
            &straddling_root,
            &image,
            RootLocation::Mapped(&map),
            &path,
            &[region(0x1000, 0x1000)],
            42,
        )
        .unwrap_err(),
        ResolveError::InvalidMapping
    );
    assert_eq!(memory.reads, 0);

    let mut missing_size = variable(4);
    missing_size.descriptor.byte_size = None;
    assert_eq!(
        solve(&mut memory, &missing_size, &image, &map, &[]).unwrap_err(),
        ResolveError::UnknownSize
    );
    let mut zero_size = variable(4);
    zero_size.descriptor.byte_size = Some(0);
    assert_eq!(
        solve(&mut memory, &zero_size, &image, &map, &[]).unwrap_err(),
        ResolveError::UnknownSize
    );
    assert_eq!(memory.reads, 0);
}

#[test]
fn guards_mapping_regions_and_address_arithmetic() {
    let mut memory = MockMemory::new(identity());
    let image = target(8, TargetEndian::Little);
    let mut map = mapping(8, TargetEndian::Little);
    map.link_region.length = 0;
    assert_eq!(
        solve(&mut memory, &variable(8), &image, &map, &[]).unwrap_err(),
        ResolveError::InvalidMapping
    );
    map = mapping(8, TargetEndian::Little);
    map.runtime_region.length = 0x200;
    assert_eq!(
        solve(&mut memory, &variable(8), &image, &map, &[]).unwrap_err(),
        ResolveError::InvalidMapping
    );

    let mut node = node(8);
    node.byte_size = Some(u64::MAX);
    node.members[1].byte_offset = Some(u64::MAX - 4);
    let mut memory = MockMemory::new(identity());
    memory.put_pointer(0x1020, 0x1200, 8, TargetEndian::Little);
    assert_eq!(
        solve(&mut memory, &variable(8), &image, &mapping(8, TargetEndian::Little),
            &[PathStep::Dereference { pointee: &node }, PathStep::Member("value")])
            .unwrap_err(),
        ResolveError::AddressOverflow
    );
}

#[test]
fn path_depth_pointer_depth_and_region_count_are_bounded() {
    let mut memory = MockMemory::new(identity());
    let image = target(4, TargetEndian::Little);
    let mapping = mapping(4, TargetEndian::Little);
    let node = node(4);
    let deep_path = vec![PathStep::Member("value"); MAX_PATH_STEPS + 1];
    assert_eq!(
        solve(&mut memory, &variable(4), &image, &mapping, &deep_path).unwrap_err(),
        ResolveError::LimitExceeded
    );
    memory.put_pointer(0x1020, 0x1200, 4, TargetEndian::Little);
    for i in 0..MAX_POINTER_HOPS {
        memory.put_pointer(0x1200 + (i as u64) * 0x10, 0x1210 + (i as u64) * 0x10, 4, TargetEndian::Little);
    }
    let pointer_path: Vec<_> = (0..MAX_POINTER_HOPS + 1)
        .flat_map(|_| [PathStep::Dereference { pointee: &node }, PathStep::Member("next")])
        .collect();
    assert_eq!(
        solve(&mut memory, &variable(4), &image, &mapping, &pointer_path).unwrap_err(),
        ResolveError::LimitExceeded
    );
    let too_many = vec![region(0x1000, 0x1000); MAX_MEMORY_REGIONS + 1];
    assert_eq!(
        resolve(&mut memory, &variable(4), &image, RootLocation::Mapped(&mapping),
            &[], &too_many, 0).unwrap_err(),
        ResolveError::LimitExceeded
    );
    assert_eq!(memory.reads, MAX_POINTER_HOPS);
}

mod xcp_simulator {
    use super::*;
    use std::time::Duration;
    use xcp_core::ecu::resolver::simulator::{SimulatedResolver, SimulationError};
    use xcp_core::xcp::SimulatedSlave;

    const TIMEOUT: Duration = Duration::from_secs(2);

    #[test]
    fn resolves_nested_pointers_over_xcp_and_versions_each_observation() {
        for (width, endian) in [(4, TargetEndian::Little), (8, TargetEndian::Big)] {
            let mut slave = SimulatedSlave::new(0x1000, 0x1000);
            for (address, value) in [(0x1020, 0x1200u32), (0x1200, 0x1300)] {
                if width == 4 {
                    slave.load(address, &value.to_le_bytes()).unwrap();
                } else {
                    slave
                        .load(address, &u64::from(value).to_be_bytes())
                        .unwrap();
                }
            }
            let mut session = SimulatedResolver::connect(
                slave,
                mapping(width, endian),
                &[region(0x1000, 0x1000)],
            )
            .unwrap();
            let node = node(width);
            let path = [
                PathStep::Dereference { pointee: &node },
                PathStep::Member("next"),
                PathStep::Dereference { pointee: &node },
                PathStep::Member("value"),
            ];
            for version in 1..=2 {
                let found = session
                    .resolve(&variable(width), &target(width, endian), &path, TIMEOUT)
                    .unwrap();
                assert_eq!(found.address, 0x1300 + u64::from(width));
                assert_eq!(found.observation_version, version);
                assert_eq!(found.steps.len(), 4);
            }
        }
    }

    #[test]
    fn rejects_expired_null_and_high_pointers_without_truncating() {
        for (value, expected) in [
            (0u64, ResolveError::NullPointer),
            (0x1_0000_1020, ResolveError::OutOfRegion),
        ] {
            let mut slave = SimulatedSlave::new(0x1000, 0x1000);
            slave.load(0x1020, &value.to_le_bytes()).unwrap();
            let mut session = SimulatedResolver::connect(
                slave,
                mapping(8, TargetEndian::Little),
                &[region(0x1000, 0x1000)],
            )
            .unwrap();
            let node = node(8);
            let path = [PathStep::Dereference { pointee: &node }];
            let image = target(8, TargetEndian::Little);
            assert!(matches!(
                session.resolve(&variable(8), &image, &path, Duration::ZERO),
                Err(SimulationError::Deadline)
            ));
            assert!(
                matches!(session.resolve(&variable(8), &image, &path, TIMEOUT), Err(SimulationError::Resolution(err)) if err == expected)
            );
        }
    }
}
