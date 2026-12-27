"""Decode whitespace-separated hexadecimal bytes into a new file."""
from pathlib import Path
import argparse


def decode(source, destination):
    data = bytes.fromhex(source.read_text(encoding="ascii"))
    with destination.open("xb") as output:
        output.write(data)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path)
    parser.add_argument("destination", type=Path)
    args = parser.parse_args()
    decode(args.source, args.destination)
