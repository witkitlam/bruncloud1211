use super::{
    capacity_poll_period, DeploymentCapacity, AVAILABLE_CAPACITY_POLL_INTERVAL,
    BUSY_CAPACITY_POLL_INTERVAL,
};

#[test]
fn full_or_unknown_capacity_is_refreshed_before_available_capacity() {
    assert_eq!(capacity_poll_period(None), BUSY_CAPACITY_POLL_INTERVAL);
    assert_eq!(
        capacity_poll_period(Some(DeploymentCapacity {
            total_slots: 1,
            free_slots: 0,
            observed_at_unix_ms: 1,
        })),
        BUSY_CAPACITY_POLL_INTERVAL
    );
    assert_eq!(
        capacity_poll_period(Some(DeploymentCapacity {
            total_slots: 1,
            free_slots: 1,
            observed_at_unix_ms: 1,
        })),
        AVAILABLE_CAPACITY_POLL_INTERVAL
    );
}
