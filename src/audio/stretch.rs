use super::PlaybackOptions;
use signalsmith_stretch::Stretch;

/// Changes the speed and the pitch of stereo frames independently.
///
/// The stretcher delays its output by its output latency plus its input
/// latency scaled by the speed. That many leading output frames are dropped,
/// and `finish` feeds enough silence to flush the rest, so N input frames
/// always produce N / speed frames aligned with the source.
pub(super) struct Stretcher {
    stretch: Stretch,
    tempo: f64,
    fed: u64,
    produced: u64,
    emitted: u64,
    skip: u64,
    flush: usize,
    output: Vec<[f32; 2]>,
}

impl Stretcher {
    pub fn new(rate: u32, options: PlaybackOptions) -> Option<Self> {
        if options.speed.is_none() && options.pitch.is_none() {
            return None;
        }
        let tempo = f64::from(options.tempo());
        let mut stretch = Stretch::preset_default(2, rate);
        stretch.set_transpose_factor_semitones(options.pitch.unwrap_or(0.0), None);
        let input_latency = stretch.input_latency() as f64;
        let output_latency = stretch.output_latency() as f64;
        Some(Self {
            stretch,
            tempo,
            fed: 0,
            produced: 0,
            emitted: 0,
            skip: (output_latency + input_latency / tempo).round() as u64,
            flush: (input_latency + output_latency * tempo).ceil() as usize + 1,
            output: Vec::new(),
        })
    }

    pub fn process(&mut self, input: &[[f32; 2]]) -> &[[f32; 2]] {
        self.fed += input.len() as u64;
        let produced = (self.fed as f64 / self.tempo).round() as u64;
        self.output.clear();
        self.output
            .resize((produced - self.produced) as usize, [0.0; 2]);
        self.produced = produced;
        self.stretch
            .process(input.as_flattened(), self.output.as_flattened_mut());
        let skipped = self.skip.min(self.output.len() as u64);
        self.skip -= skipped;
        let frames = &self.output[skipped as usize..];
        self.emitted += frames.len() as u64;
        frames
    }

    pub fn finish(&mut self) -> &[[f32; 2]] {
        let remaining =
            ((self.fed as f64 / self.tempo).round() as u64).saturating_sub(self.emitted);
        let silence = vec![[0.0; 2]; self.flush];
        let frames = self.process(&silence);
        &frames[..frames.len().min(remaining as usize)]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::TAU;

    const RATE: u32 = 48_000;

    fn burst(frequency: f32) -> Vec<[f32; 2]> {
        let rate = RATE as usize;
        (0..2 * rate)
            .map(|i| {
                let sample = if (rate..rate + rate / 2).contains(&i) {
                    0.5 * (TAU * frequency * i as f32 / RATE as f32).sin()
                } else {
                    0.0
                };
                [sample, sample]
            })
            .collect()
    }

    fn stretch(speed: f32, semitones: f32, input: &[[f32; 2]], chunks: &[usize]) -> Vec<[f32; 2]> {
        let options = PlaybackOptions {
            speed: Some(speed),
            pitch: Some(semitones),
            ..Default::default()
        };
        let mut stretcher = Stretcher::new(RATE, options).unwrap();
        let mut output = Vec::new();
        let mut offset = 0;
        for &size in chunks.iter().cycle() {
            if offset == input.len() {
                break;
            }
            let end = (offset + size).min(input.len());
            output.extend_from_slice(stretcher.process(&input[offset..end]));
            offset = end;
        }
        output.extend_from_slice(stretcher.finish());
        output
    }

    fn loud_range(output: &[[f32; 2]]) -> (usize, usize) {
        let window = RATE as usize / 100;
        let loud: Vec<usize> = output
            .chunks(window)
            .enumerate()
            .filter(|(_, frames)| {
                let energy = frames.iter().map(|[left, _]| left * left).sum::<f32>();
                (energy / frames.len() as f32).sqrt() > 0.1
            })
            .map(|(index, _)| index * window)
            .collect();
        (*loud.first().unwrap(), *loud.last().unwrap() + window)
    }

    fn frequency(frames: &[[f32; 2]]) -> f32 {
        let crossings = frames
            .windows(2)
            .filter(|pair| pair[0][0] < 0.0 && pair[1][0] >= 0.0)
            .count();
        crossings as f32 * RATE as f32 / frames.len() as f32
    }

    #[test]
    fn changes_speed_and_pitch_independently_and_keeps_timing_across_chunk_sizes() {
        let input = burst(440.0);
        let rate = RATE as f32;
        for (speed, semitones) in [
            (1.0, 12.0),
            (1.0, -12.0),
            (1.0, 7.0),
            (2.0, 0.0),
            (0.5, 0.0),
            (1.5, -5.0),
            (0.75, 3.0),
        ] {
            for chunks in [&[1152][..], &[333, 4096, 1000], &[input.len()]] {
                let output = stretch(speed, semitones, &input, chunks);
                let length = (input.len() as f32 / speed).round() as usize;
                assert_eq!(output.len(), length, "{speed}x {semitones} semitones");
                let (start, end) = loud_range(&output);
                let (expected_start, expected_end) = (rate / speed, 1.5 * rate / speed);
                let tolerance = rate / 50.0;
                assert!(
                    (start as f32 - expected_start).abs() <= tolerance,
                    "{speed}x {semitones} semitones started at {start}"
                );
                assert!(
                    (end as f32 - expected_end).abs() <= tolerance,
                    "{speed}x {semitones} semitones ended at {end}"
                );
                let middle = expected_start + (expected_end - expected_start) * 0.2;
                let span = (expected_end - expected_start) * 0.6;
                let measured = frequency(&output[middle as usize..(middle + span) as usize]);
                let expected = 440.0 * 2_f32.powf(semitones / 12.0);
                assert!(
                    (measured - expected).abs() < expected * 0.02,
                    "{speed}x {semitones} semitones gave {measured} Hz"
                );
            }
        }
    }

    #[test]
    fn clips_shorter_than_the_latency_still_produce_every_frame() {
        for (speed, expected) in [(1.0, 10), (2.0, 5), (0.5, 20)] {
            let options = PlaybackOptions {
                speed: Some(speed),
                pitch: Some(5.0),
                ..Default::default()
            };
            let mut stretcher = Stretcher::new(RATE, options).unwrap();
            assert!(stretcher.process(&[[0.25; 2]; 10]).is_empty());
            assert_eq!(stretcher.finish().len(), expected);
        }
    }

    #[test]
    fn default_speed_and_pitch_skip_the_stage() {
        assert!(Stretcher::new(RATE, PlaybackOptions::default()).is_none());
    }
}
