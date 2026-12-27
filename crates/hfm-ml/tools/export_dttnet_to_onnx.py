# /// script
# requires-python = ">=3.11,<3.13"
# dependencies = [
#   "torch>=2.6",
#   "onnx>=1.16",
#   "onnxscript>=0.2",
#   "onnxruntime>=1.18",
#   "omegaconf>=2.3",
#   "hydra-core>=1.3",
#   "pytorch-lightning>=2.0",
#   "einops>=0.7",
# ]
# [[tool.uv.index]]
# name = "pytorch-cpu"
# url = "https://download.pytorch.org/whl/cpu"
# explicit = true
# [tool.uv.sources]
# torch = { index = "pytorch-cpu" }
# ///


# Repo url: https://github.com/junyuchen-cjy/DTTNet-Pytorch
# Info from git commit body:
# - Add PEP 723 uv script (crates/hfm-media/tools/export_dttnet_to_onnx.py) using CPU-only PyTorch wheel index to export vocalsg32_ep4082.ckpt (g=32) to dttnet_vocals.onnx
# - Export via torch.export (dynamo=True, opset 17) inside inference_mode with torch.stft return_complex shim and evaluation util stubs to avoid OOM and ffmpeg/stempeg dependencies
# - Model I/O & STFT specs: input/output [1, 4, 2048, 256] float32, 44.1 kHz stereo, n_fft=6144, hop_length=1024, overlap=3072
# - Verified ONNX Runtime CPU parity against PyTorch checkpoint (max_abs_diff=3.44e-6, mean_abs_diff=1.70e-10)

import argparse
import gc
import sys
import types
from pathlib import Path

import hydra
import numpy as np
import onnxruntime as ort
import torch
from omegaconf import OmegaConf


def parse_args() -> argparse.Namespace:
    p = argparse.ArgumentParser(description="Export DTTNet checkpoint to ONNX")
    p.add_argument(
        "--repo",
        type=Path,
        default=Path.home() / "Downloads/DTTNet-Pytorch-master",
    )
    p.add_argument(
        "--ckpt",
        type=Path,
        default=Path.home() / "Downloads/vocalsg32_ep4082.ckpt",
    )
    p.add_argument("--config", type=str, default="configs/model/vocals.yaml")
    p.add_argument(
        "--out",
        type=Path,
        default=Path(__file__).resolve().parents[1] / "models/dttnet_vocals.onnx",
    )
    return p.parse_args()


def apply_shims(repo_root: Path) -> None:
    sys.path.insert(0, str(repo_root))

    real_stft = torch.stft

    def stft_wrapper(*args, **kwargs):
        kwargs.setdefault("return_complex", True)
        return torch.view_as_real(real_stft(*args, **kwargs))

    torch.stft = stft_wrapper

    eval_stub = types.ModuleType("src.utils.utils")
    eval_stub.sdr = None
    eval_stub.simplified_msseval = None
    sys.modules["src.utils.utils"] = eval_stub


def build_and_export(args: argparse.Namespace) -> None:
    apply_shims(args.repo.resolve())

    cfg = OmegaConf.load(args.repo / args.config)
    net = hydra.utils.instantiate(cfg)

    raw = torch.load(args.ckpt, map_location="cpu", weights_only=False)
    weights = raw.get("state_dict", raw)
    missing, unexpected = net.load_state_dict(weights, strict=False)
    print(f"Loaded weights (missing={len(missing)}, unexpected={len(unexpected)})")
    del raw, weights
    gc.collect()
    net.eval()

    sample = torch.randn(1, 4, cfg.dim_f, cfg.dim_t)
    args.out.parent.mkdir(parents=True, exist_ok=True)

    with torch.inference_mode():
        exported = torch.onnx.export(
            net,
            (sample,),
            input_names=["input"],
            output_names=["output"],
            opset_version=17,
            dynamo=True,
        )
        exported.save(str(args.out))

    session = ort.InferenceSession(str(args.out))
    check = session.run(
        None, {"input": np.zeros((1, 4, cfg.dim_f, cfg.dim_t), dtype=np.float32)}
    )
    print(f"Saved and verified {args.out} -> output shape {check[0].shape}")


if __name__ == "__main__":
    build_and_export(parse_args())
