use super::bits::{Bits, Error, Result};
use super::book::Book;

pub(super) struct Residue {
    kind: u32,
    begin: usize,
    end: usize,
    partition: usize,
    classifications: usize,
    classbook: usize,
    books: Vec<[Option<usize>; 8]>,
}

impl Residue {
    pub fn read(bits: &mut Bits<'_>, books: &[Book]) -> Result<Self> {
        let kind = bits.read(16)?;
        if kind > 2 {
            return Err(Error::Invalid("reserved Vorbis residue type"));
        }
        let begin = bits.read(24)? as usize;
        let end = bits.read(24)? as usize;
        let partition = bits.read(24)? as usize + 1;
        let classifications = bits.read(6)? as usize + 1;
        let classbook = bits.read(8)? as usize;
        if begin > end || classbook >= books.len() {
            return Err(Error::Invalid("invalid Vorbis residue range or classbook"));
        }
        let mut possible = 1usize;
        for _ in 0..books[classbook].dimensions {
            possible = possible
                .checked_mul(classifications)
                .ok_or(Error::Invalid("Vorbis residue classword overflow"))?;
            if possible > books[classbook].entries {
                return Err(Error::Invalid("Vorbis residue classbook is too small"));
            }
        }
        let mut cascades = Vec::with_capacity(classifications);
        for _ in 0..classifications {
            let low = bits.read(3)?;
            let high = if bits.flag()? { bits.read(5)? } else { 0 };
            cascades.push(low | high << 3);
        }
        let mut stages = Vec::with_capacity(classifications);
        for cascade in cascades {
            let mut row = [None; 8];
            for (stage, target) in row.iter_mut().enumerate() {
                if cascade & (1 << stage) != 0 {
                    let book = bits.read(8)? as usize;
                    if !books.get(book).is_some_and(Book::has_lookup) {
                        return Err(Error::Invalid("invalid Vorbis residue vector book"));
                    }
                    *target = Some(book);
                }
            }
            stages.push(row);
        }
        Ok(Self {
            kind,
            begin,
            end,
            partition,
            classifications,
            classbook,
            books: stages,
        })
    }

    pub fn decode(
        &self,
        bits: &mut Bits<'_>,
        books: &[Book],
        channels: &[usize],
        skip: &[bool],
        output: &mut [Vec<f64>],
    ) -> Result<()> {
        if channels.is_empty() || channels.iter().all(|&channel| skip[channel]) {
            return Ok(());
        }
        let n = output[channels[0]].len();
        if self.kind == 2 {
            let mut interleaved = vec![vec![0.0; n * channels.len()]];
            let result = self.decode_vectors(bits, books, &[false], &mut interleaved);
            for (sample, &value) in interleaved[0].iter().enumerate() {
                output[channels[sample % channels.len()]][sample / channels.len()] = value;
            }
            result
        } else {
            let mut vectors = channels.iter().map(|_| vec![0.0; n]).collect::<Vec<_>>();
            let flags = channels
                .iter()
                .map(|&channel| skip[channel])
                .collect::<Vec<_>>();
            let result = self.decode_vectors(bits, books, &flags, &mut vectors);
            for (&channel, vector) in channels.iter().zip(vectors) {
                output[channel] = vector;
            }
            result
        }
    }

    fn decode_vectors(
        &self,
        bits: &mut Bits<'_>,
        books: &[Book],
        skip: &[bool],
        output: &mut [Vec<f64>],
    ) -> Result<()> {
        let length = output[0].len();
        let begin = self.begin.min(length);
        let end = self.end.min(length);
        let partitions = (end - begin) / self.partition;
        if partitions == 0 {
            return Ok(());
        }
        let dimension = books[self.classbook].dimensions;
        let mut classifications = vec![vec![0; partitions]; output.len()];
        for pass in 0..8 {
            let mut partition = 0;
            while partition < partitions {
                if pass == 0 {
                    for (channel, classes) in classifications.iter_mut().enumerate() {
                        if skip[channel] {
                            continue;
                        }
                        let mut word = match books[self.classbook].scalar(bits) {
                            Ok(word) => word,
                            Err(Error::End) => return Ok(()),
                            Err(error) => return Err(error),
                        };
                        for index in (0..dimension).rev() {
                            if partition + index < partitions {
                                classes[partition + index] = word % self.classifications;
                            }
                            word /= self.classifications;
                        }
                    }
                }
                for _ in 0..dimension {
                    if partition == partitions {
                        break;
                    }
                    for (channel, vector) in output.iter_mut().enumerate() {
                        if skip[channel] {
                            continue;
                        }
                        let class = classifications[channel][partition];
                        if let Some(book) = self.books[class][pass] {
                            let offset = begin + partition * self.partition;
                            let result = self.partition(
                                bits,
                                &books[book],
                                &mut vector[offset..offset + self.partition],
                            );
                            match result {
                                Ok(()) => {}
                                Err(Error::End) => return Ok(()),
                                Err(error) => return Err(error),
                            }
                        }
                    }
                    partition += 1;
                }
            }
        }
        Ok(())
    }

    fn partition(&self, bits: &mut Bits<'_>, book: &Book, output: &mut [f64]) -> Result<()> {
        if self.kind == 0 {
            let step = output.len() / book.dimensions;
            for start in 0..step {
                for (component, value) in book.vector(bits)?.enumerate() {
                    output[start + component * step] += value;
                }
            }
        } else {
            let mut position = 0;
            while position < output.len() {
                for (target, value) in output[position..].iter_mut().zip(book.vector(bits)?) {
                    *target += value;
                    position += 1;
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::tests::BitWriter;

    fn book(dimensions: u32, vector: bool) -> Book {
        let mut b = BitWriter::default();
        b.put(0x564342, 24);
        b.put(dimensions, 16);
        b.put(if vector { 2 } else { 1 }, 24);
        b.put(0, 1);
        b.put(0, 1);
        b.put(0, 5);
        if vector {
            b.put(0, 5);
        }
        b.put(if vector { 2 } else { 0 }, 4);
        if vector {
            b.put(0, 32);
            b.put((788 << 21) | 1, 32);
            b.put(4, 4);
            b.put(0, 1);
            for value in [3, 7, 11, 17] {
                b.put(value, 5);
            }
        }
        Book::read(&mut Bits::new(&b.bytes), &mut 10000).unwrap()
    }

    #[test]
    fn all_three_residue_formats_use_their_defined_interleave() {
        let books = [book(2, false), book(2, true)];
        for kind in 0..3 {
            for stage in [0, 7] {
                let mut stages = [None; 8];
                stages[stage] = Some(1);
                let residue = Residue {
                    kind,
                    begin: 1,
                    end: 9,
                    partition: 4,
                    classifications: 1,
                    classbook: 0,
                    books: vec![stages],
                };
                // Class=0, vectors=0,1,1,0: a single classword covers two partitions.
                let mut bits = Bits::new(&[0b0_1_1_0_0]);
                let mut output =
                    vec![vec![0.0; if kind == 2 { 8 } else { 11 }]; if kind == 2 { 2 } else { 1 }];
                let channels = (0..output.len()).collect::<Vec<_>>();
                residue
                    .decode(&mut bits, &books, &channels, &[false, true], &mut output)
                    .unwrap();
                if kind == 0 {
                    assert_eq!(output[0], [0., 3., 11., 7., 17., 11., 3., 17., 7., 0., 0.]);
                }
                if kind == 1 {
                    assert_eq!(output[0], [0., 3., 7., 11., 17., 11., 17., 3., 7., 0., 0.]);
                }
                if kind == 2 {
                    assert_eq!(output[0], [0., 7., 17., 17., 7., 0., 0., 0.]);
                    assert_eq!(output[1], [3., 11., 11., 3., 0., 0., 0., 0.]);
                }
            }
        }
    }

    #[test]
    fn setup_requires_a_classbook_with_every_class_combination() {
        let books = [book(2, false), book(2, true)];
        let setup = |classes: u32| {
            let mut b = BitWriter::default();
            b.put(1, 16);
            b.put(0, 24);
            b.put(8, 24);
            b.put(3, 24);
            b.put(classes - 1, 6);
            b.put(1, 8); // Book 1 has two entries of two dimensions.
            b.put(0, 4 * classes);
            b.bytes.extend([0; 8]);
            Residue::read(&mut Bits::new(&b.bytes), &books)
        };
        assert!(setup(1).is_ok());
        assert!(setup(2).is_err());
    }

    #[test]
    fn a_skipped_channel_takes_no_bits_from_its_bundle() {
        let books = [book(2, false), book(2, true)];
        let residue = Residue {
            kind: 1,
            begin: 0,
            end: 8,
            partition: 4,
            classifications: 1,
            classbook: 0,
            books: vec![[Some(1), None, None, None, None, None, None, None]],
        };
        for skipped in [0, 1] {
            let mut flags = [false; 2];
            flags[skipped] = true;
            let mut bits = Bits::new(&[0b0_1_1_0_0]);
            let mut output = vec![vec![0.0; 8]; 2];
            residue
                .decode(&mut bits, &books, &[0, 1], &flags, &mut output)
                .unwrap();
            assert_eq!(bits.remaining(), 3);
            assert_eq!(output[skipped], [0.0; 8]);
            assert_eq!(output[1 - skipped], [3., 7., 11., 17., 11., 17., 3., 7.]);
        }
    }

    #[test]
    fn a_partition_takes_only_the_vector_values_it_can_hold() {
        // A 65535-value vector fills a one-value partition. Walking all of it
        // would take tens of seconds for this small packet.
        let mut b = BitWriter::default();
        b.put(0x564342, 24);
        b.put(65535, 16);
        b.put(2, 24);
        b.put(0, 2);
        b.put(0, 10);
        b.put(1, 4);
        b.put(0, 32);
        b.put((788 << 21) | 1, 32);
        b.put(4, 4);
        b.put(0, 1);
        b.put(3, 5);
        let wide = Book::read(&mut Bits::new(&b.bytes), &mut 10000).unwrap();
        let books = [book(2, false), wide];
        let residue = Residue {
            kind: 1,
            begin: 0,
            end: 8192,
            partition: 1,
            classifications: 1,
            classbook: 0,
            books: vec![[Some(1), None, None, None, None, None, None, None]],
        };
        // Each partition takes one class bit and one vector bit.
        let packet = [0; 16384];
        let channels: Vec<_> = (0..8).collect();
        let started = std::time::Instant::now();
        let mut output = vec![vec![0.0; 8192]; 8];
        residue
            .decode(
                &mut Bits::new(&packet),
                &books,
                &channels,
                &[false; 8],
                &mut output,
            )
            .unwrap();
        assert_eq!(output, vec![vec![3.0; 8192]; 8]);
        assert!(started.elapsed().as_secs() < 5);
    }

    #[test]
    fn residue_clamps_its_range_and_skipped_bundles_consume_no_bits() {
        let books = [book(2, false), book(2, true)];
        let residue = Residue {
            kind: 1,
            begin: 7,
            end: 20,
            partition: 4,
            classifications: 1,
            classbook: 0,
            books: vec![[Some(1), None, None, None, None, None, None, None]],
        };
        let mut bits = Bits::new(&[0b100]);
        let mut output = vec![vec![0.0; 11]];
        residue
            .decode(&mut bits, &books, &[0], &[true], &mut output)
            .unwrap();
        assert_eq!(bits.remaining(), 8);
        assert_eq!(output[0], [0.; 11]);
        residue
            .decode(&mut bits, &books, &[0], &[false], &mut output)
            .unwrap();
        assert_eq!(output[0], [0., 0., 0., 0., 0., 0., 0., 3., 7., 11., 17.]);
        let residue = Residue {
            begin: 20,
            end: 21,
            ..residue
        };
        let remaining = bits.remaining();
        residue
            .decode(&mut bits, &books, &[0], &[false], &mut output)
            .unwrap();
        assert_eq!(bits.remaining(), remaining);
    }
}
