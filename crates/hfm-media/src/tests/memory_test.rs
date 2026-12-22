#[cfg(test)]
mod tests {

    use crate::memory::SlotPool;

    #[test]
    fn test_claim_release_single() {
        const SIZE: usize = 128;
        const NUM_SLOTS: usize = 4;
        let pool = SlotPool::<SIZE>::new(NUM_SLOTS);

        // First claim gets slot 0, generation 0.
        let packed = pool.try_claim().unwrap();
        let (idx, generation) = SlotPool::<SIZE>::unpack_index(packed);
        assert_eq!(idx, 0);
        assert_eq!(generation, 0);

        // Write and verify.
        pool.with_payload_mut(packed, |payload| {
            payload[0] = 42;
            assert_eq!(payload[0], 42);
        });

        // Release slot 0.
        pool.discard_slot(packed);

        // Because the free list is FIFO, the next claim gets slot 1 (not slot 0).
        let packed2 = pool.try_claim().unwrap();
        let (idx2, gen2) = SlotPool::<SIZE>::unpack_index(packed2);
        assert_eq!(idx2, 1);
        assert_eq!(gen2, 0); // first use of slot 1

        pool.discard_slot(packed2);

        // Continue claiming and releasing slots 2 and 3 so slot 0 becomes free again.
        for _ in 0..2 {
            let p = pool.try_claim().unwrap();
            pool.discard_slot(p);
        }

        // Now claim again. The free list has cycled back to slot 0,
        // and its generation must have been incremented.
        let packed3 = pool.try_claim().unwrap();
        let (idx3, gen3) = SlotPool::<SIZE>::unpack_index(packed3);
        assert_eq!(idx3, 0);
        assert_eq!(gen3, 1); // generation incremented after first release
    }

    #[test]
    fn test_concurrent_stress() {
        const SIZE: usize = 128;
        const NUM_SLOTS: usize = 16;
        const ITERATIONS: usize = 10000;
        const NUM_THREADS: usize = 4;

        use std::sync::Arc;
        use std::thread;

        let pool = Arc::new(SlotPool::<SIZE>::new(NUM_SLOTS));
        let mut handles = vec![];

        for t in 0..NUM_THREADS {
            let pool = Arc::clone(&pool);
            handles.push(
                std::thread::Builder::new()
                    .name(format!("stress-test-{}", t))
                    .spawn(move || {
                        let mut claimed = 0;
                        for _ in 0..ITERATIONS {
                            if let Some(packed) = pool.try_claim() {
                                // Write thread id and verify.
                                pool.with_payload_mut(packed, |payload| {
                                    payload[0] = t as u8;
                                    assert_eq!(payload[0], t as u8);
                                });
                                pool.discard_slot(packed);
                                claimed += 1;
                            } else {
                                thread::yield_now();
                            }
                        }
                        claimed
                    })
                    .unwrap(),
            );
        }

        let total: usize = handles.into_iter().map(|h| h.join().unwrap()).sum();
        assert!(total > 0);
    }

    #[test]
    fn test_pool_exhaustion_and_double_discard_safety() {
        const SIZE: usize = 64;
        let pool = SlotPool::<SIZE>::new(2);

        let s0 = pool.try_claim().unwrap();
        let s1 = pool.try_claim().unwrap();
        assert!(pool.try_claim().is_none(), "Pool should be exhausted");

        pool.set_pts_ns(s0, 123_456);
        pool.set_seek_gen(s0, 7);
        assert_eq!(pool.get_pts_ns(s0), 123_456);
        assert_eq!(pool.get_seek_gen(s0), 7);

        // Discarding s0 twice must not push duplicate indices onto the free list.
        pool.discard_slot(s0);
        pool.discard_slot(s0);

        let s0_reclaimed = pool.try_claim().unwrap();
        assert!(pool.try_claim().is_none(), "Duplicate free entry detected");

        pool.discard_slot(s1);
        pool.discard_slot(s0_reclaimed);
    }
}
