"""The text reader: convolutions down to one column per 4 pixels, two
bidirectional LSTM layers along the line, and a character (or blank) for
each column, trained with CTC."""

import torch
from torch import nn


def block(cin: int, cout: int) -> nn.Sequential:
    return nn.Sequential(nn.Conv2d(cin, cout, 3, padding=1, bias=False), nn.BatchNorm2d(cout), nn.ReLU(inplace=True))


class Reader(nn.Module):
    def __init__(self, characters: int, hidden: int = 160):
        super().__init__()
        self.conv = nn.Sequential(
            block(1, 32),
            nn.MaxPool2d(2),  # 16
            block(32, 64),
            nn.MaxPool2d(2),  # 8, a quarter of the width
            block(64, 128),
            block(128, 128),
            nn.MaxPool2d((2, 1)),  # 4
            block(128, 192),
            block(192, 192),
            nn.MaxPool2d((2, 1)),  # 2
            nn.Conv2d(192, 256, (2, 1), bias=False),  # 1
            nn.BatchNorm2d(256),
            nn.ReLU(inplace=True),
        )
        self.rnn = nn.LSTM(256, hidden, num_layers=2, bidirectional=True, batch_first=True, dropout=0.1)
        self.out = nn.Linear(2 * hidden, characters + 1)

    def forward(self, x: torch.Tensor) -> torch.Tensor:
        """(n, 1, 32, w) in 0..1, ink dark → (n, w/4, characters + 1) logits;
        0 is the blank."""
        f = self.conv(x).squeeze(2).transpose(1, 2)
        f, _ = self.rnn(f)
        return self.out(f)


class Exported(nn.Module):
    """For ONNX: 0..255 in, probabilities out."""

    def __init__(self, reader: Reader):
        super().__init__()
        self.reader = reader

    def forward(self, image: torch.Tensor) -> torch.Tensor:
        return self.reader(image / 255.0).softmax(-1)


def decode(logits: torch.Tensor, characters: list[str]) -> list[str]:
    """Greedy CTC: the best character for each column, repeats and blanks
    dropped."""
    out = []
    for row in logits.argmax(-1).tolist():
        text, last = [], 0
        for k in row:
            if k != last and k != 0:
                text.append(characters[k - 1])
            last = k
        out.append("".join(text))
    return out
