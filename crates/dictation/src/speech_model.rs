use crate::speech_features::{BANDS, SpeechFeatures};
use anyhow::{Context as _, Result, ensure};
use ort::{
    session::{Session, builder::GraphOptimizationLevel},
    value::Tensor,
};
use std::{cmp::Ordering, fs, path::Path};

pub(super) struct SpeechModel {
    encoder: Session,
    decoder: Session,
    vocabulary: Vec<String>,
    features: SpeechFeatures,
}

impl SpeechModel {
    pub(super) fn load(directory: &Path) -> Result<Self> {
        let mut vocabulary = Vec::new();
        for line in fs::read_to_string(directory.join("vocab.txt"))?.lines() {
            if let Some((token, index)) = line.split_once(' ') {
                let index = index.parse::<usize>()?;
                if index >= vocabulary.len() {
                    vocabulary.resize(
                        index.checked_add(1).context("invalid token index")?,
                        String::new(),
                    );
                }
                vocabulary[index] = token.to_owned();
            }
        }
        ensure!(!vocabulary.is_empty(), "empty speech vocabulary");
        let session = |files: &[&str]| -> Result<Session> {
            let path = files
                .iter()
                .map(|file| directory.join(file))
                .find(|path| path.is_file())
                .context("missing speech model")?;
            Ok(Session::builder()?
                .with_optimization_level(GraphOptimizationLevel::Level3)
                .map_err(ort::Error::<()>::from)?
                .with_intra_threads(4)
                .map_err(ort::Error::<()>::from)?
                .with_inter_threads(1)
                .map_err(ort::Error::<()>::from)?
                .commit_from_file(path)?)
        };
        Ok(Self {
            encoder: session(&[
                "encoder-model.onnx",
                "encoder.onnx",
                "encoder-model.int8.onnx",
            ])?,
            decoder: session(&[
                "decoder_joint-model.onnx",
                "decoder_joint-model.int8.onnx",
                "decoder_joint.onnx",
                "decoder-model.onnx",
            ])?,
            vocabulary,
            features: SpeechFeatures::new(),
        })
    }

    pub(super) fn transcribe(&mut self, samples: Vec<f32>) -> Result<String> {
        let features = self.features.extract(samples)?;
        let frames = features.len() / BANDS;
        let output = self.encoder.run(ort::inputs!(
            "audio_signal" => Tensor::from_array(([1, BANDS, frames], features))?,
            "length" => Tensor::from_array(([1], vec![frames as i64]))?
        ))?;
        let (shape, encoded) = output
            .get("outputs")
            .context("missing encoder output")?
            .try_extract_tensor::<f32>()?;
        let &[1, channels, steps] = shape.as_ref() else {
            anyhow::bail!("invalid speech encoder dimensions");
        };
        let channels = usize::try_from(channels)?;
        let steps = usize::try_from(steps)?;
        let blank = self.vocabulary.len() - 1;
        let mut previous = blank;
        let zero_state = || Tensor::from_array(([2, 1, 640], vec![0.0f32; 2 * 640]));
        let mut hidden = zero_state()?.into_dyn();
        let mut cell = zero_state()?.into_dyn();
        let mut frame = 0;
        let mut emitted = 0;
        let mut text = String::new();
        while frame < steps {
            let input: Vec<_> = encoded
                .chunks_exact(steps)
                .map(|channel| channel[frame])
                .collect();
            let mut output = self.decoder.run(ort::inputs!(
                "encoder_outputs" => Tensor::from_array(([1, channels, 1], input))?,
                "targets" => Tensor::from_array(([1, 1], vec![previous as i32]))?,
                "target_length" => Tensor::from_array(([1], vec![1i32]))?,
                "input_states_1" => &hidden,
                "input_states_2" => &cell
            ))?;
            let (_, logits) = output
                .get("outputs")
                .context("missing decoder output")?
                .try_extract_tensor::<f32>()?;
            let (tokens, durations) = logits
                .split_at_checked(self.vocabulary.len())
                .context("short decoder output")?;
            let token = argmax(tokens).unwrap_or(blank);
            let duration = argmax(durations).unwrap_or(0);
            if token != blank {
                hidden = output
                    .remove("output_states_1")
                    .context("missing decoder hidden state")?;
                cell = output
                    .remove("output_states_2")
                    .context("missing decoder cell state")?;
                append_token(&mut text, &self.vocabulary[token]);
                previous = token;
                emitted += 1;
            }
            if duration > 0 || token == blank || emitted >= 10 {
                frame += duration.max(1);
                emitted = 0;
            }
        }
        Ok(text.trim().to_owned())
    }
}

fn argmax(values: &[f32]) -> Option<usize> {
    values
        .iter()
        .enumerate()
        .max_by(|(_, a), (_, b)| a.partial_cmp(b).unwrap_or(Ordering::Equal))
        .map(|(index, _)| index)
}

fn append_token(text: &mut String, token: &str) {
    if token.starts_with('<') && token.ends_with('>') && token != "<unk>" {
        return;
    }
    if token.bytes().all(|byte| byte.is_ascii_digit()) {
        let letters = text
            .chars()
            .rev()
            .take_while(|c| c.is_alphabetic())
            .take(2)
            .count();
        if letters == 2 || (letters == 1 && text.ends_with('a')) {
            text.push(' ');
        }
    }
    text.push_str(&token.replace('▁', " "));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decoder_preserves_token_spacing_and_ignores_special_tokens() {
        let mut text = String::new();
        for token in [
            "▁pay", "24", "▁a", "4", "▁A", "4", "▁", "<blk>", "<unk>", ".",
        ] {
            append_token(&mut text, token);
        }
        assert_eq!(text.trim(), "pay 24 a 4 A4 <unk>.");
        assert_eq!(argmax(&[0., 1., 1., 0.]), Some(2));
    }
}
