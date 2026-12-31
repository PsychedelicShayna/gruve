"""The few names that compiled Coconut can refer to. A graph runs without Coconut installed."""
from functools import partial as _coconut_partial  # f$(x)


def _coconut_base_compose(first, *rest):
    """`f ..> g`. Each step is (function, stars, whether it stops at None)."""
    def composed(*args, **kwargs):
        value = first(*args, **kwargs)
        for step, stars, careful in rest:
            if careful and value is None:
                return None
            value = step(value) if stars == 0 else step(*value) if stars == 1 else step(**value)
        return value
    return composed


__all__ = ["_coconut_partial", "_coconut_base_compose"]
