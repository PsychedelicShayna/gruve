"""Finds a place for every part that has none: left to right along the wires, with few crossings."""
from collections import defaultdict

STEP_X, STEP_Y = 52, 36
BESIDE = 12  # How far a wire stays away from what it goes around.


def find_columns(ids, wires):
    """How many wires lie between a part and the beginning, on the longest way."""
    before = defaultdict(set)
    for start, end in wires:
        if start in ids and end in ids:
            before[end].add(start)
    columns = {}

    def find(id, seen=()):
        if id not in columns:
            columns[id] = max((find(other, (*seen, id)) + 1 for other in before[id] if other not in seen), default=0)
        return columns[id]

    for id in ids:
        find(id)
    # What nothing leads to stands right before what needs it, and not far away at the beginning.
    after = defaultdict(set)
    for start, end in wires:
        after[start].add(end)
    for id in ids:
        if not before[id] and after[id] and columns[id] == 0:
            columns[id] = max(0, min(columns[other] for other in after[id] if other in columns) - 1)
    return columns


def arrange(sizes, wires, start=(0, 0)):
    """Places as {id: (x, y)} for parts with these sizes, as {id: (width, height)}. Wires are (from, to)."""
    ids = list(sizes)
    columns = find_columns(ids, wires)
    rows = defaultdict(list)
    for id in ids:
        rows[columns[id]].append(id)
    links = defaultdict(list)
    for one, other in wires:
        if one in sizes and other in sizes:
            links[one].append(other)
            links[other].append(one)
    # Every part goes near the middle of those it is wired to. A few rounds are enough.
    height = {id: 0.0 for id in ids}
    for column in rows.values():
        for row, id in enumerate(column):
            height[id] = row
    for step in range(8):
        for number in sorted(rows, reverse=step % 2 == 1):
            near = {}
            for id in rows[number]:
                others = [height[other] for other in links[id] if (columns[other] < number) == (step % 2 == 0)]
                near[id] = sum(others) / len(others) if others else height[id]
            rows[number].sort(key=near.get)
            for row, id in enumerate(rows[number]):
                height[id] = row - (len(rows[number]) - 1) / 2
    places, x = {}, start[0]
    for number in sorted(rows):
        column = rows[number]
        total = sum(sizes[id][1] for id in column) + STEP_Y * (len(column) - 1)
        y = start[1] - total / 2
        # Lean towards where the wires come from, as long as the column stays in one piece.
        wanted = [places[other][1] + sizes[other][1] / 2 for id in column for other in links[id] if other in places]
        if wanted:
            y += .6 * (sum(wanted) / len(wanted) - start[1])
        for id in column:
            places[id] = round(x / 8) * 8, round(y / 8) * 8
            y += sizes[id][1] + STEP_Y
        x += max(sizes[id][0] for id in column) + STEP_X
    return places


def find_lane(points, others):
    """Where a wire can go past what is in its way, as (left, right, y), or None if nothing is.

    `points` are the wire as it would go, and `others` what stands there, as (left, top, right, bottom).
    """
    start, end = points[0], points[-1]
    ahead = [box for box in others if box[0] > start[0] and box[2] < end[0]]
    blocking = [box for box in ahead if any(box[0] < x < box[2] and box[1] < y < box[3] for x, y in points)]
    if not blocking:
        return None
    best = None
    for is_above in True, False:
        near = list(blocking)
        for _ in range(len(ahead) + 1):
            left, right = min(box[0] for box in near) - BESIDE, max(box[2] for box in near) + BESIDE
            y = min(box[1] for box in near) - BESIDE if is_above else max(box[3] for box in near) + BESIDE
            more = [
                box for box in ahead if box not in near and box[0] < right and left < box[2] and box[1] < y < box[3]
            ]
            if not more:
                # The flatter way: how steep it goes to the lane, and from there to the end.
                cost = abs(y - start[1]) / max(8, left - start[0]) + abs(y - end[1]) / max(8, end[0] - right)
                if best is None or cost < best[0]:
                    best = cost, (left, right, y)
                break
            near += more
    return best and best[1]


def find_gap(place, size, others):
    """The nearest place to this one, going down, where nothing is in the way."""
    x, y = place
    width, height = size
    while any(x < left + wide + 16 and left < x + width + 16 and y < top + high + 16 and top < y + height + 16
              for left, top, wide, high in others):
        y += 24
    return x, y
