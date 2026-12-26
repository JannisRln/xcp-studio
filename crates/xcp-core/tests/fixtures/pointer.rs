//! Synthetic linked-list metadata shared by the simulator example and tests.
use xcp_core::ecu::resolver::{EcuIdentity, MemoryRegion, RuntimeMapping};
use xcp_core::metadata::{
    AddressProvenance, TargetEndian, TargetInfo, TypeDescriptor, TypeKind, TypeMember,
    TypedVariable,
};

pub fn identity() -> EcuIdentity {
    EcuIdentity {
        ecu_fingerprint: [0xA1; 16],
        image_fingerprint: [0xB2; 16],
        session_generation: 7,
        mapping_generation: 11,
    }
}

pub fn region(start: u64, length: u64) -> MemoryRegion {
    MemoryRegion { start, length }
}

pub fn target(width: u8, endian: TargetEndian) -> TargetInfo {
    TargetInfo {
        architecture: "synthetic-target".into(),
        elf_address_bytes: width,
        endian,
    }
}

pub fn mapping(width: u8, endian: TargetEndian) -> RuntimeMapping {
    RuntimeMapping {
        identity: identity(),
        link_region: region(0x100, 0x100),
        runtime_region: region(0x1000, 0x100),
        target_endian: endian,
        pointer_bytes: width,
    }
}

pub fn descriptor(name: &str, kind: TypeKind, byte_size: u64) -> TypeDescriptor {
    TypeDescriptor {
        name: name.to_owned(),
        kind,
        byte_size: Some(byte_size),
        element_count: None,
        element_type: None,
        members: Vec::new(),
    }
}

pub fn pointer(name: &str, width: u8) -> TypeDescriptor {
    let mut result = descriptor("Node*", TypeKind::Pointer, u64::from(width));
    result.element_type = Some(name.to_owned());
    result
}

pub fn node(width: u8) -> TypeDescriptor {
    let pointer = pointer("Node", width);
    let value = descriptor("u32", TypeKind::UnsignedInteger, 4);
    TypeDescriptor {
        name: "Node".to_owned(),
        kind: TypeKind::Structure,
        byte_size: Some(u64::from(width) + 4),
        element_count: None,
        element_type: None,
        members: vec![
            TypeMember {
                name: "next".to_owned(),
                byte_offset: Some(0),
                descriptor: pointer,
            },
            TypeMember {
                name: "value".to_owned(),
                byte_offset: Some(u64::from(width)),
                descriptor: value,
            },
        ],
    }
}

pub fn variable(width: u8) -> TypedVariable {
    TypedVariable {
        name: "global_head".to_owned(),
        compilation_unit: Some("fixture.c".to_owned()),
        descriptor: pointer("Node", width),
        address: AddressProvenance::LinkTime(0x120),
    }
}
