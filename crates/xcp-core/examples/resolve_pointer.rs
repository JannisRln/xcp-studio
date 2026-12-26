//! Run with cargo run -p xcp-core --example resolve_pointer
#[path = "../tests/fixtures/pointer.rs"]
mod fixture;

use std::time::Duration;
use xcp_core::ecu::resolver::{simulator::SimulatedResolver, PathStep};
use xcp_core::metadata::TargetEndian;
use xcp_core::xcp::SimulatedSlave;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut slave = SimulatedSlave::new(0x1000, 0x1000);
    slave.load(0x1020, &0x1200u32.to_le_bytes())?;
    slave.load(0x1200, &0x1300u32.to_le_bytes())?;
    let mut session = SimulatedResolver::connect(
        slave,
        fixture::mapping(4, TargetEndian::Little),
        &[fixture::region(0x1000, 0x1000)],
    )?;
    let node = fixture::node(4);
    let result = session.resolve(
        &fixture::variable(4),
        &fixture::target(4, TargetEndian::Little),
        &[
            PathStep::Dereference { pointee: &node },
            PathStep::Member("next"),
            PathStep::Dereference { pointee: &node },
            PathStep::Member("value"),
        ],
        Duration::from_secs(2),
    )?;
    println!(
        "XCP simulator | global_head->next->value @ {:#X}",
        result.address
    );
    for step in result.steps {
        println!("{step:?}");
    }
    Ok(())
}
