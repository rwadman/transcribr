"""A small CenterNet: a residual encoder to 1/32, a feature pyramid back up
to 1/4, and per-class centre heatmaps with box sizes and offsets. Only
plain convolutions, batch norm, ReLU and nearest upsampling, so it
exports to ONNX and runs anywhere."""

import torch
import torch.nn.functional as F
from torch import nn


def conv(i: int, o: int, stride: int = 1) -> nn.Sequential:
    return nn.Sequential(
        nn.Conv2d(i, o, 3, stride, 1, bias=False), nn.BatchNorm2d(o), nn.ReLU(inplace=True)
    )


class Block(nn.Module):
    def __init__(self, i: int, o: int, stride: int = 1):
        super().__init__()
        self.a = conv(i, o, stride)
        self.b = nn.Sequential(nn.Conv2d(o, o, 3, 1, 1, bias=False), nn.BatchNorm2d(o))
        self.skip = (
            nn.Identity()
            if i == o and stride == 1
            else nn.Sequential(nn.Conv2d(i, o, 1, stride, bias=False), nn.BatchNorm2d(o))
        )

    def forward(self, x):
        return F.relu(self.b(self.a(x)) + self.skip(x))


class Detector(nn.Module):
    def __init__(self, classes: int, widths=(32, 64, 128, 192, 256), head: int = 96):
        super().__init__()
        w = widths
        self.stem = nn.Sequential(conv(1, w[0], 2), Block(w[0], w[0]))  # 1/2
        self.s4 = nn.Sequential(Block(w[0], w[1], 2), Block(w[1], w[1]))
        self.s8 = nn.Sequential(Block(w[1], w[2], 2), Block(w[2], w[2]))
        self.s16 = nn.Sequential(Block(w[2], w[3], 2), Block(w[3], w[3]), Block(w[3], w[3]))
        self.s32 = nn.Sequential(Block(w[3], w[4], 2), Block(w[4], w[4]))
        self.lat = nn.ModuleList(nn.Conv2d(c, head, 1) for c in w[1:])
        self.smooth = nn.ModuleList(conv(head, head) for _ in w[1:-1])
        self.heat = nn.Sequential(conv(head, head), nn.Conv2d(head, classes, 1))
        self.reg = nn.Sequential(conv(head, head), nn.Conv2d(head, 4, 1))
        nn.init.constant_(self.heat[-1].bias, -2.19)

    def forward(self, x):
        """`x`: (n, 1, h, w) in 0..1, white paper, with h and w multiples of
        32. Returns the heatmap logits (n, classes, h/4, w/4) and
        (n, 4, h/4, w/4): log width and height in output cells, and the
        centre's offset within its cell."""
        x = self.stem(x)
        f4 = self.s4(x)
        f8 = self.s8(f4)
        f16 = self.s16(f8)
        f32 = self.s32(f16)
        y = self.lat[3](f32)
        for f, lat, smooth in zip((f16, f8, f4), self.lat[2::-1], self.smooth[::-1]):
            y = smooth(lat(f) + F.interpolate(y, scale_factor=2.0, mode="nearest"))
        return self.heat(y), self.reg(y)


class Exported(nn.Module):
    """What the ONNX file computes: the image in 0..255, and for output the
    heatmap after a sigmoid, zero except at local maxima, and the boxes."""

    def __init__(self, model: Detector):
        super().__init__()
        self.model = model

    def forward(self, x):
        heat, reg = self.model(x / 255.0)
        heat = torch.sigmoid(heat)
        peaks = F.max_pool2d(heat, 3, 1, 1)
        return heat * (peaks == heat).float(), reg


def focal_loss(logits, target):
    """CenterNet's penalty-reduced focal loss, per object."""
    p = torch.sigmoid(logits).clamp(1e-4, 1 - 1e-4)
    pos = target.eq(1).float()
    neg = 1 - pos
    pos_loss = torch.log(p) * (1 - p) ** 2 * pos
    neg_loss = torch.log(1 - p) * p**2 * (1 - target) ** 4 * neg
    n = pos.sum().clamp(min=1)
    return -(pos_loss.sum() + neg_loss.sum()) / n


def reg_loss(pred, target, mask):
    m = mask.unsqueeze(1)
    return (F.l1_loss(pred * m, target * m, reduction="sum")) / m.sum().clamp(min=1)
