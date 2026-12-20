//! Factorization of the `pq` challenge that starts the key exchange.

fn gcd(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

#[inline]
fn mul_mod(a: u64, b: u64, n: u64) -> u64 {
    ((a as u128 * b as u128) % n as u128) as u64
}

/// Splits `pq` into two factors `(p, q)` with `p <= q`.
///
/// `pq` is meant to be a product of two primes below 2^32, which takes about
/// a millisecond. A prime, 0 or 1 comes back as `(1, pq)`.
pub fn factorize(pq: u64) -> (u64, u64) {
    if pq < 4 {
        return (1, pq);
    }
    if pq % 2 == 0 {
        return (2, pq / 2);
    }

    // Pollard's rho with Floyd's cycle detection. The differences are
    // multiplied together so that one gcd covers a batch of steps.
    const BATCH: usize = 128;
    // A prime would loop forever, so a round stops once its walk has surely cycled.
    let limit = ((pq as f64).sqrt().sqrt() as usize + 2) * 64;

    for c in 1..64u64 {
        let step = |x: u64| (mul_mod(x, x, pq) + c) % pq;
        let (mut x, mut y) = (2u64, 2u64);
        let mut steps = 0;

        let factor = 'round: loop {
            let (saved_x, saved_y) = (x, y);
            let mut product = 1u64;
            for _ in 0..BATCH {
                x = step(x);
                y = step(step(y));
                product = mul_mod(product, x.abs_diff(y), pq);
            }
            steps += BATCH;

            let d = gcd(product, pq);
            if d == 1 {
                if steps > limit {
                    break 'round pq;
                }
                continue;
            }
            if d != pq {
                break 'round d;
            }
            // The batch held both factors, so walk it again one step at a time.
            (x, y) = (saved_x, saved_y);
            loop {
                x = step(x);
                y = step(step(y));
                let d = gcd(x.abs_diff(y), pq);
                if d != 1 {
                    break 'round d;
                }
            }
        };

        if factor != pq {
            let other = pq / factor;
            return (factor.min(other), factor.max(other));
        }
    }

    (1, pq)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn telegrams_documented_example() {
        // From the key exchange example in Telegram's documentation.
        assert_eq!(factorize(0x17ED48941A08F981), (0x494C553B, 0x53911073));
    }

    #[test]
    fn products_of_primes() {
        for (p, q) in [
            (3u64, 5u64),
            (1_000_003, 1_000_033),
            (2_147_483_629, 2_147_483_647),
            (4_294_967_291, 4_294_967_279),
            (65_537, 65_537),
        ] {
            assert_eq!(factorize(p * q), (p.min(q), p.max(q)), "{p} * {q}");
        }
    }

    #[test]
    fn edge_cases() {
        assert_eq!(factorize(0), (1, 0));
        assert_eq!(factorize(1), (1, 1));
        assert_eq!(factorize(9), (3, 3));
        assert_eq!(factorize(2 * 1_000_003), (2, 1_000_003));
        // A prime has no factors to find.
        assert_eq!(factorize(1_000_003), (1, 1_000_003));
        assert_eq!(factorize(2_147_483_647), (1, 2_147_483_647));
    }
}
