"""List every node, by group, with what goes in and what comes out: python -m gruve.nodes"""
from .store import catalogue

groups = {}
for spec in catalogue().values():
    groups.setdefault(spec.group, []).append(spec)
for group, specs in groups.items():
    print(group)
    for spec in specs:
        print(f"  {spec.id:18} {spec.signature}")
