"""Run the isolated TCP SDK and console peer fixture."""
from importlib import import_module
import os

if __name__ == "__main__":
    os.environ["TEMPORI_TCP_TEST"] = "1"
    import_module("unified-smoke").boot("smp=3")
