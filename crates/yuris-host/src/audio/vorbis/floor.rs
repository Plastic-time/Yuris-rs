use super::bits::{Bits, Error, Result, ilog};
use super::book::Book;

pub(super) enum Floor {
    Zero(Floor0),
    One(Floor1),
}

pub(super) struct Floor0 {
    order: usize,
    rate: f64,
    bark_size: usize,
    amplitude_bits: u32,
    amplitude_offset: f64,
    books: Vec<usize>,
}

struct Class {
    dimensions: usize,
    subclasses: u32,
    master: usize,
    books: Vec<Option<usize>>,
}

pub(super) struct Floor1 {
    partitions: Vec<usize>,
    classes: Vec<Class>,
    multiplier: i32,
    x: Vec<usize>,
    neighbors: Vec<(usize, usize)>,
    sorted: Vec<usize>,
}

impl Floor {
    pub fn read(bits: &mut Bits<'_>, books: &[Book]) -> Result<Self> {
        match bits.read(16)? {
            0 => Floor0::read(bits, books).map(Self::Zero),
            1 => Floor1::read(bits, books).map(Self::One),
            _ => Err(Error::Invalid("reserved Vorbis floor type")),
        }
    }

    pub fn decode(
        &self,
        bits: &mut Bits<'_>,
        books: &[Book],
        n: usize,
    ) -> Result<Option<Vec<f64>>> {
        match self {
            Self::Zero(config) => config.decode(bits, books, n),
            Self::One(config) => config.decode(bits, books, n),
        }
    }
}

impl Floor0 {
    fn read(bits: &mut Bits<'_>, books: &[Book]) -> Result<Self> {
        let order = bits.read(8)? as usize;
        let rate = f64::from(bits.read(16)?);
        let bark_size = bits.read(16)? as usize;
        let amplitude_bits = bits.read(6)?;
        let amplitude_offset = f64::from(bits.read(8)?);
        let count = bits.read(4)? as usize + 1;
        if rate == 0.0 || bark_size == 0 {
            return Err(Error::Invalid("zero Vorbis floor 0 rate or Bark map"));
        }
        let mut indices = Vec::with_capacity(count);
        for _ in 0..count {
            let index = bits.read(8)? as usize;
            if !books.get(index).is_some_and(Book::has_lookup) {
                return Err(Error::Invalid("invalid Vorbis floor 0 vector book"));
            }
            indices.push(index);
        }
        Ok(Self {
            order,
            rate,
            bark_size,
            amplitude_bits,
            amplitude_offset,
            books: indices,
        })
    }

    fn decode(&self, bits: &mut Bits<'_>, books: &[Book], n: usize) -> Result<Option<Vec<f64>>> {
        let amplitude = bits.read64(self.amplitude_bits)?;
        if amplitude == 0 {
            return Ok(None);
        }
        let selected = bits.read(ilog(self.books.len()))? as usize;
        let index = *self
            .books
            .get(selected)
            .ok_or(Error::Invalid("reserved Vorbis floor 0 book number"))?;
        let book = &books[index];
        let mut coefficients = Vec::with_capacity(self.order);
        let mut last = 0.0;
        while coefficients.len() < self.order {
            let room = self.order - coefficients.len();
            let mut next_last = last;
            for value in book.vector(bits)?.take(room) {
                next_last = value + last;
                coefficients.push(next_last);
            }
            last = next_last;
        }
        self.curve(amplitude, &coefficients, n).map(Some)
    }

    fn curve(&self, amplitude: u64, coefficients: &[f64], n: usize) -> Result<Vec<f64>> {
        let max = (1u64 << self.amplitude_bits) - 1;
        let amp = amplitude as f64 * self.amplitude_offset / max as f64;
        let scale = self.bark_size as f64 / bark(self.rate * 0.5);
        let coefficients = coefficients
            .iter()
            .map(|value| value.cos())
            .collect::<Vec<_>>();
        let mut result = Vec::with_capacity(n);
        let mut previous = usize::MAX;
        let mut value = 0.0;
        for bin in 0..n {
            let map = ((bark(self.rate * 0.5 * bin as f64 / n as f64) * scale).floor() as usize)
                .min(self.bark_size - 1);
            if map != previous {
                let cosine = (std::f64::consts::PI * map as f64 / self.bark_size as f64).cos();
                let odd = !self.order.is_multiple_of(2);
                let mut p = if odd {
                    1.0 - cosine * cosine
                } else {
                    (1.0 - cosine) * 0.5
                };
                let mut q = if odd { 0.25 } else { (1.0 + cosine) * 0.5 };
                for (index, &coefficient) in coefficients.iter().enumerate() {
                    let delta = coefficient - cosine;
                    if index % 2 == 0 {
                        q *= 4.0 * delta * delta;
                    } else {
                        p *= 4.0 * delta * delta;
                    }
                }
                value = (0.11512925 * (amp / (p + q).sqrt() - self.amplitude_offset)).exp();
                if !value.is_finite() {
                    return Err(Error::Invalid("non-finite Vorbis floor 0 curve"));
                }
                previous = map;
            }
            result.push(value);
        }
        Ok(result)
    }
}

fn bark(frequency: f64) -> f64 {
    13.1 * (0.00074 * frequency).atan()
        + 2.24 * (0.0000000185 * frequency * frequency).atan()
        + 0.0001 * frequency
}

impl Floor1 {
    fn read(bits: &mut Bits<'_>, books: &[Book]) -> Result<Self> {
        let count = bits.read(5)? as usize;
        let mut partitions = Vec::with_capacity(count);
        for _ in 0..count {
            partitions.push(bits.read(4)? as usize);
        }
        let classes_count = partitions.iter().max().map_or(0, |&maximum| maximum + 1);
        let mut classes = Vec::with_capacity(classes_count);
        for _ in 0..classes_count {
            let dimensions = bits.read(3)? as usize + 1;
            let subclasses = bits.read(2)?;
            let master = if subclasses == 0 {
                0
            } else {
                bits.read(8)? as usize
            };
            if subclasses != 0 && master >= books.len() {
                return Err(Error::Invalid("invalid Vorbis floor master book"));
            }
            let mut subbooks = Vec::with_capacity(1 << subclasses);
            for _ in 0..(1 << subclasses) {
                let raw = bits.read(8)? as usize;
                if raw > books.len() {
                    return Err(Error::Invalid("invalid Vorbis floor subclass book"));
                }
                subbooks.push(raw.checked_sub(1));
            }
            classes.push(Class {
                dimensions,
                subclasses,
                master,
                books: subbooks,
            });
        }
        let multiplier = bits.read(2)? as i32 + 1;
        let range_bits = bits.read(4)?;
        let mut x = vec![0, 1 << range_bits];
        for &class in &partitions {
            if x.len() + classes[class].dimensions > 65 {
                return Err(Error::Invalid("Vorbis floor has more than 65 points"));
            }
            for _ in 0..classes[class].dimensions {
                let value = bits.read(range_bits)? as usize;
                if x.contains(&value) {
                    return Err(Error::Invalid("duplicate Vorbis floor point"));
                }
                x.push(value);
            }
        }
        let mut neighbors = vec![(0, 0); x.len()];
        for index in 2..x.len() {
            let low = (0..index)
                .filter(|&old| x[old] < x[index])
                .max_by_key(|&old| x[old]);
            let high = (0..index)
                .filter(|&old| x[old] > x[index])
                .min_by_key(|&old| x[old]);
            neighbors[index] = (
                low.ok_or(Error::Invalid("missing lower floor neighbor"))?,
                high.ok_or(Error::Invalid("missing upper floor neighbor"))?,
            );
        }
        let mut sorted = (0..x.len()).collect::<Vec<_>>();
        sorted.sort_unstable_by_key(|&index| x[index]);
        Ok(Self {
            partitions,
            classes,
            multiplier,
            x,
            neighbors,
            sorted,
        })
    }

    fn decode(&self, bits: &mut Bits<'_>, books: &[Book], n: usize) -> Result<Option<Vec<f64>>> {
        if !bits.flag()? {
            return Ok(None);
        }
        let range = [256, 128, 86, 64][self.multiplier as usize - 1];
        let mut y = Vec::with_capacity(self.x.len());
        y.push((bits.read(ilog(range - 1))? as i32).min(range as i32 - 1));
        y.push((bits.read(ilog(range - 1))? as i32).min(range as i32 - 1));
        for &partition in &self.partitions {
            let class = &self.classes[partition];
            let mut value = if class.subclasses == 0 {
                0
            } else {
                books[class.master].scalar(bits)?
            };
            for _ in 0..class.dimensions {
                let book = class.books[value & ((1 << class.subclasses) - 1)];
                value >>= class.subclasses;
                y.push(match book {
                    Some(index) => books[index].scalar(bits)? as i32,
                    None => 0,
                });
            }
        }
        let (y, active) = self.unwrap(y, range as i32);
        let mut output = vec![0.0; n];
        let mut low_x = 0;
        let mut low_y = y[0] * self.multiplier;
        for &index in self.sorted.iter().skip(1) {
            if active[index] {
                let high_x = self.x[index];
                let high_y = y[index] * self.multiplier;
                render_line(low_x, low_y, high_x, high_y, &mut output);
                low_x = high_x;
                low_y = high_y;
            }
        }
        if low_x < n {
            output[low_x..].fill(inverse_db(low_y));
        }
        Ok(Some(output))
    }

    fn unwrap(&self, mut y: Vec<i32>, range: i32) -> (Vec<i32>, Vec<bool>) {
        let mut active = vec![false; y.len()];
        active[0] = true;
        active[1] = true;
        for index in 2..y.len() {
            let (low, high) = self.neighbors[index];
            let predicted = render_point(self.x[low], y[low], self.x[high], y[high], self.x[index]);
            let value = y[index];
            let highroom = range - predicted;
            let lowroom = predicted;
            let room = highroom.min(lowroom) * 2;
            y[index] = if value != 0 {
                active[low] = true;
                active[high] = true;
                active[index] = true;
                if value >= room {
                    if highroom > lowroom {
                        value - lowroom + predicted
                    } else {
                        predicted - value + highroom - 1
                    }
                } else if value & 1 != 0 {
                    predicted - (value + 1) / 2
                } else {
                    predicted + value / 2
                }
            } else {
                predicted
            };
            y[index] = y[index].clamp(0, range - 1);
        }
        (y, active)
    }
}

fn render_point(x0: usize, y0: i32, x1: usize, y1: i32, x: usize) -> i32 {
    let delta = y1 - y0;
    let offset = delta.abs() * (x - x0) as i32 / (x1 - x0) as i32;
    if delta < 0 { y0 - offset } else { y0 + offset }
}

fn render_line(x0: usize, y0: i32, x1: usize, y1: i32, output: &mut [f64]) {
    if x0 >= output.len() {
        return;
    }
    let delta = y1 - y0;
    let width = (x1 - x0) as i32;
    let base = delta / width;
    let step = if delta < 0 { base - 1 } else { base + 1 };
    let remainder = delta.abs() - base.abs() * width;
    let mut error = 0;
    let mut y = y0;
    output[x0] = inverse_db(y);
    let end = x1.min(output.len());
    for value in &mut output[x0 + 1..end] {
        error += remainder;
        if error >= width {
            error -= width;
            y += step;
        } else {
            y += base;
        }
        *value = inverse_db(y);
    }
}

fn inverse_db(value: i32) -> f64 {
    use std::sync::OnceLock;
    // Vorbis I section 10.1: 140 dB in 256 logarithmic steps.
    static TABLE: OnceLock<[f64; 256]> = OnceLock::new();
    TABLE.get_or_init(|| {
        std::array::from_fn(|index| 10f64.powf((index as f64 - 255.0) * 140.0 / 5120.0))
    })[value.clamp(0, 255) as usize]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::tests::BitWriter;

    fn scalar_book() -> Book {
        let mut bits = BitWriter::default();
        bits.put(0x564342, 24);
        bits.put(1, 16);
        bits.put(1, 24);
        bits.put(0, 1);
        bits.put(0, 1);
        bits.put(0, 5);
        bits.put(0, 4);
        Book::read(&mut Bits::new(&bits.bytes), &mut 1000).unwrap()
    }

    fn four_symbol_book(sparse: bool) -> Book {
        let mut bits = BitWriter::default();
        bits.put(0x564342, 24);
        bits.put(1, 16);
        bits.put(if sparse { 8 } else { 4 }, 24);
        bits.put(0, 1);
        bits.put(u32::from(sparse), 1);
        for index in 0..if sparse { 8 } else { 4 } {
            if sparse {
                bits.put(u32::from(index % 2 == 0), 1);
            }
            if !sparse || index % 2 == 0 {
                bits.put(1, 5);
            }
        }
        bits.put(0, 4);
        Book::read(&mut Bits::new(&bits.bytes), &mut 10000).unwrap()
    }

    fn floor_one(
        partitions: u32,
        dimensions: u32,
        subclasses: u32,
        master: u32,
        subbook: u32,
        duplicate: bool,
    ) -> Vec<u8> {
        let mut bits = BitWriter::default();
        bits.put(1, 16);
        bits.put(partitions, 5);
        for _ in 0..partitions {
            bits.put(0, 4);
        }
        bits.put(dimensions - 1, 3);
        bits.put(subclasses, 2);
        if subclasses != 0 {
            bits.put(master, 8);
        }
        for _ in 0..1 << subclasses {
            bits.put(subbook, 8);
        }
        bits.put(0, 2);
        bits.put(7, 4);
        for index in 0..partitions * dimensions {
            bits.put(if duplicate { 1 } else { index + 1 }, 7);
        }
        bits.bytes
    }

    #[test]
    fn floor_setup_validates_books_unique_points_and_the_65_point_limit() {
        let books = [scalar_book()];
        assert!(Floor::read(&mut Bits::new(&floor_one(21, 3, 0, 0, 0, false)), &books).is_ok());
        assert!(Floor::read(&mut Bits::new(&floor_one(8, 8, 0, 0, 0, false)), &books).is_err());
        assert!(Floor::read(&mut Bits::new(&floor_one(1, 3, 0, 0, 0, true)), &books).is_err());
        assert!(Floor::read(&mut Bits::new(&floor_one(1, 3, 1, 0, 1, false)), &books).is_ok());
        assert!(Floor::read(&mut Bits::new(&floor_one(1, 3, 1, 1, 1, false)), &books).is_err());
        assert!(Floor::read(&mut Bits::new(&floor_one(1, 3, 1, 0, 2, false)), &books).is_err());
    }

    #[test]
    fn floor_one_packet_uses_master_subclasses_and_channel_curve_prediction() {
        let books = [four_symbol_book(false), four_symbol_book(true)];
        let mut encoded = BitWriter::default();
        encoded.put(1, 16);
        encoded.put(1, 5);
        encoded.put(0, 4);
        encoded.put(2, 3);
        encoded.put(1, 2);
        encoded.put(0, 8);
        encoded.put(1, 8);
        encoded.put(2, 8);
        encoded.put(0, 2);
        encoded.put(7, 4);
        for x in [1, 2, 3] {
            encoded.put(x, 7);
        }
        let floor = Floor::read(&mut Bits::new(&encoded.bytes), &books).unwrap();
        let mut packet = BitWriter::default();
        packet.put(1, 1);
        packet.put(60, 8);
        packet.put(140, 8);
        packet.put(3, 2); // Master scalar 3 chooses book1, book1, book0.
        packet.put(2, 2);
        packet.put(1, 2);
        packet.put(3, 2); // Raw Y corrections 2,4,3.
        let curve = floor
            .decode(&mut Bits::new(&packet.bytes), &books, 13)
            .unwrap()
            .unwrap();
        let expected = [60, 61, 63, 61, 61, 62, 62, 63, 64, 64, 65, 66, 66].map(inverse_db);
        assert_eq!(curve, expected);
    }

    #[test]
    fn floor_one_ranges_follow_the_multiplier() {
        for (multiplier, width, top) in [(1, 8, 255), (2, 7, 127), (3, 7, 85), (4, 6, 63)] {
            let mut setup = BitWriter::default();
            setup.put(1, 16);
            setup.put(0, 5);
            setup.put(multiplier - 1, 2);
            setup.put(3, 4);
            let floor = Floor::read(&mut Bits::new(&setup.bytes), &[]).unwrap();
            let mut packet = BitWriter::default();
            packet.put(1, 1);
            packet.put(top, width);
            packet.put((1 << width) - 1, width);
            let mut bits = Bits::new(&packet.bytes);
            let curve = floor.decode(&mut bits, &[], 13).unwrap().unwrap();
            let expected = inverse_db((top * multiplier) as i32);
            assert_eq!(curve, [expected; 13]);
            assert!(bits.remaining() < 8);
        }
    }

    fn floor_zero_header(rate: u32, bark_size: u32, book: u32) -> Vec<u8> {
        let mut bits = BitWriter::default();
        bits.put(0, 16);
        bits.put(5, 8);
        bits.put(rate, 16);
        bits.put(bark_size, 16);
        bits.put(4, 6);
        bits.put(63, 8);
        bits.put(1, 4); // Two books.
        bits.put(0, 8);
        bits.put(book, 8);
        bits.bytes
    }

    fn floor_zero_book(minimum: u32) -> Book {
        let mut bits = BitWriter::default();
        bits.put(0x564342, 24);
        bits.put(3, 16);
        bits.put(1, 24);
        bits.put(0, 1);
        bits.put(0, 1);
        bits.put(0, 5);
        bits.put(2, 4);
        bits.put((786 << 21) | minimum, 32); // minimum/4.
        bits.put((786 << 21) | 1, 32); // delta=1/4.
        bits.put(1, 4);
        bits.put(0, 1);
        bits.put(0, 2);
        bits.put(1, 2);
        bits.put(2, 2);
        Book::read(&mut Bits::new(&bits.bytes), &mut 1000).unwrap()
    }

    #[test]
    fn floor_zero_books_use_ilog_count_and_carry_the_last_vector_value() {
        let books = [floor_zero_book(2), floor_zero_book(1)];
        let encoded = floor_zero_header(32003, 97, 1);
        let Floor::Zero(floor) = Floor::read(&mut Bits::new(&encoded), &books).unwrap() else {
            panic!("floor type");
        };
        let mut packet = BitWriter::default();
        packet.put(7, 4);
        packet.put(1, 2);
        packet.put(1, 1);
        packet.put(0, 1);
        let mut bits = Bits::new(&packet.bytes);
        let curve = floor.decode(&mut bits, &books, 13).unwrap().unwrap();
        let expected = floor.curve(7, &[0.25, 0.5, 0.75, 1.0, 1.25], 13).unwrap();
        assert_eq!(curve, expected);
        assert_eq!(bits.remaining(), 0);
        assert!(
            floor
                .decode(&mut Bits::new(&[0]), &books, 13)
                .unwrap()
                .is_none()
        );
        assert!(floor.decode(&mut Bits::new(&[]), &books, 13).is_err());
        assert!(floor.decode(&mut Bits::new(&[0x27]), &books, 13).is_err()); // Reserved list index 2.
        assert!(Floor::read(&mut Bits::new(&floor_zero_header(0, 97, 1)), &books).is_err());
        assert!(Floor::read(&mut Bits::new(&floor_zero_header(32003, 0, 1)), &books).is_err());
        assert!(Floor::read(&mut Bits::new(&floor_zero_header(32003, 97, 2)), &books).is_err());
        assert!(Floor::read(&mut Bits::new(&encoded), &[scalar_book(), scalar_book()]).is_err());
    }

    #[test]
    fn floor_line_uses_signed_truncation_and_excludes_the_last_point() {
        assert_eq!(render_point(3, 17, 10, 4, 6), 12);
        let mut output = [9.0; 11];
        render_line(3, 17, 10, 4, &mut output);
        for (index, y) in [17, 16, 14, 12, 10, 8, 6].into_iter().enumerate() {
            assert_eq!(output[index + 3], inverse_db(y));
        }
        assert_eq!(output[2], 9.0);
        assert_eq!(output[10], 9.0);
        render_line(3, 20, 10, 31, &mut output);
        for (index, y) in [20, 21, 23, 24, 26, 27, 29].into_iter().enumerate() {
            assert_eq!(output[index + 3], inverse_db(y));
        }
    }

    #[test]
    fn floor_one_unwrap_covers_zero_odd_even_and_both_room_branches() {
        let floor = Floor1 {
            partitions: Vec::new(),
            classes: Vec::new(),
            multiplier: 1,
            x: vec![0, 16, 8],
            neighbors: vec![(0, 0), (0, 0), (0, 1)],
            sorted: vec![0, 2, 1],
        };
        for (value, expected, active) in [
            (0, 100, false),
            (5, 97, true),
            (6, 103, true),
            (220, 220, true),
        ] {
            let (values, flags) = floor.unwrap(vec![60, 140, value], 256);
            assert_eq!(values, [60, 140, expected]);
            assert_eq!(flags, [true, true, active]);
        }
        assert_eq!(floor.unwrap(vec![200, 220, 120], 256).0, [200, 220, 135]);
        assert_eq!(floor.unwrap(vec![60, 140, 500], 256).0, [60, 140, 255]);
        // Equal rooms take the branch that goes down.
        assert_eq!(floor.unwrap(vec![128, 128, 256], 256).0, [128, 128, 0]);
        assert_eq!(floor.unwrap(vec![200, 220, 500], 256).0, [200, 220, 0]);
    }

    #[test]
    fn floor_zero_even_and_odd_filters_use_distinct_endpoint_factors() {
        assert_eq!(bark(0.0), 0.0);
        assert!((bark(1000.0) - 8.487056586868698).abs() < 1e-12);
        let even = Floor0 {
            order: 2,
            rate: 32003.0,
            bark_size: 97,
            amplitude_bits: 4,
            amplitude_offset: 63.0,
            books: Vec::new(),
        };
        let odd = Floor0 {
            order: 1,
            rate: 32003.0,
            bark_size: 97,
            amplitude_bits: 4,
            amplitude_offset: 63.0,
            books: Vec::new(),
        };
        let coefficients = [std::f64::consts::FRAC_PI_2, std::f64::consts::PI];
        let ev = even.curve(7, &coefficients, 13).unwrap();
        let od = odd.curve(7, &coefficients[..1], 13).unwrap();
        // At omega zero: even p=0, q=4; odd p=0, q=1.
        assert!((ev[0] - (0.11512925_f64 * (7.0 * 63.0 / 15.0 / 2.0 - 63.0)).exp()).abs() < 1e-14);
        assert!((od[0] - (0.11512925_f64 * (7.0 * 63.0 / 15.0 - 63.0)).exp()).abs() < 1e-14);
        assert_ne!(ev[7], od[7]);
        // Each bin takes the curve at the Bark step of its own frequency:
        // bin 2 of 13 is step 58 of 97.
        let cosine = (std::f64::consts::PI * 58.0 / 97.0).cos();
        let p = (1.0 - cosine) * 0.5 * 4.0 * (-1.0 - cosine) * (-1.0 - cosine);
        let q = (1.0 + cosine) * 0.5 * 4.0 * cosine * cosine;
        let expected = 7.0 * 63.0 / 15.0 / (p + q).sqrt() - 63.0;
        assert!((ev[2] / (0.11512925 * expected).exp() - 1.0).abs() < 1e-12);
        assert!(even.curve(7, &[0.0, 0.0], 13).is_err());
    }
}
