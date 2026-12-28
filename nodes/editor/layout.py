"""Place the nodes of a graph so that its wires run from left to right and seldom cross.

This knows nothing of Qt or of graphs, only of boxes with places at their sides.
"""
from collections import namedtuple

# A box. `inputs` and `outputs` are how far below its top each wire can end. `pin` is a place chosen by hand.
Item = namedtuple("Item", "id width height inputs outputs pin is_start", defaults=(None, False))
# From an output of one box to an input of another, both by their index.
Wire = namedtuple("Wire", "source out target into")

ACROSS, BETWEEN = 48, 22  # The space between two columns, and between two boxes above each other.
LANE = 10                 # The height that a wire takes where it passes a column.


def find_columns(items, wires):
    """How far to the right each box stands: after everything that it needs."""
    needs, users = {item.id: [] for item in items}, {item.id: [] for item in items}
    for wire in wires:
        needs[wire.target].append(wire.source)
        users[wire.source].append(wire.target)
    columns = {}

    def find(id):
        if id not in columns:
            columns[id] = 1 + max(map(find, needs[id]), default=-1)
        return columns[id]

    for item in items:
        find(item.id)
    for item in reversed(items):
        if not needs[item.id] and not item.is_start:
            # What needs nothing stands next to the first one that uses it, and on its own after the inputs.
            columns[item.id] = max(min((columns[user] for user in users[item.id]), default=2) - 1, 0)
    return columns


def settle(wishes, heights):
    """Tops in this order that come as close to the wishes as they can without touching."""
    blocks, offset, offsets = [], 0, []
    for wish, height in zip(wishes, heights):
        offsets.append(offset)
        blocks.append([wish - offset, 1])
        offset += height + BETWEEN
        while len(blocks) > 1 and blocks[-2][0] >= blocks[-1][0]:  # Those that would touch move as one.
            value, count = blocks.pop()
            blocks[-1] = [(blocks[-1][0] * blocks[-1][1] + value * count) / (blocks[-1][1] + count),
                          blocks[-1][1] + count]
    tops = [value for value, count in blocks for _ in range(count)]
    return [top + offset for top, offset in zip(tops, offsets)]


def arrange(items, wires):
    """Where each box goes, {id: (x, y)}, and through which places each wire passes, by its index.

    A box with a pin takes no room in its column, so nobody moves because of it. Whoever takes from it stands
    to the right of it.
    """
    if not items:
        return {}, {}
    boxes = {item.id: item for item in items}
    columns = find_columns(items, wires)
    # A wire that passes other columns takes a lane in each of them. All wires from one output share it.
    links, paths = [], {}
    for number, wire in enumerate(wires):
        before, path = (wire.source, wire.out), []
        for column in range(columns[wire.source] + 1, columns[wire.target]):
            lane = "lane", wire.source, wire.out, column
            if lane not in boxes:
                boxes[lane] = Item(lane, 0, LANE, (LANE / 2,), (LANE / 2,))
                columns[lane] = column
                links.append((*before, lane, 0))
            before = lane, 0
            path.append(lane)
        links.append((*before, wire.target, wire.into))
        paths[number] = path

    count = max(columns.values()) + 1
    order = [[id for id in boxes if columns[id] == column and not boxes[id].pin] for column in range(count)]
    pinned = [[item.id for item in items if columns[item.id] == column and item.pin] for column in range(count)]
    into, out_of = {}, {}
    for source, out, target, place in links:
        into.setdefault(target, []).append((source, boxes[source].outputs[out], boxes[target].inputs[place]))
        out_of.setdefault(source, []).append((target, boxes[target].inputs[place], boxes[source].outputs[out]))

    tops = dict.fromkeys(boxes, 0)
    for column in order:
        tops |= zip(column, settle([0] * len(column), [boxes[id].height for id in column]))
    for step in range(6):
        is_forward = step % 2 == 0
        neighbours = into if is_forward else out_of
        for number in range(count) if is_forward else reversed(range(count)):
            column, wishes = order[number], {}
            for id in (*column, *pinned[number]):
                near = neighbours.get(id)
                wishes[id] = sum(tops[other] + theirs - own for other, theirs, own in near) / len(near) if near \
                    else tops[id]
            tops |= wishes
            if step < 4:
                column.sort(key=lambda id: wishes[id] + boxes[id].height / 2)
            tops |= zip(column, settle([wishes[id] for id in column], [boxes[id].height for id in column]))

    places, left = {id: (0, tops[id]) for id in boxes}, 0
    for column in filter(None, order):
        left = max([left, *(boxes[source].pin[0] + boxes[source].width + ACROSS for id in column
                            for source, _, _ in into.get(id, ()) if boxes[source].pin)])
        for id in column:
            places[id] = left, tops[id]
        left += max(boxes[id].width for id in column) + ACROSS
    start_x, start_y = places[items[0].id]
    places = {id: (round(x - start_x), round(y - start_y)) for id, (x, y) in places.items()}
    routes = {number: [(places[lane][0], places[lane][1] + LANE / 2) for lane in path]
              for number, path in paths.items()}
    places = {item.id: places[item.id] for item in items}
    if any(item.pin for item in items):
        _make_way(items, places)
        pinned = {item.id for item in items if item.pin}
        routes = {number: [] if {wires[number].source, wires[number].target} & pinned else route
                  for number, route in routes.items()}
    return places, routes


def _make_way(items, places):
    """Put the pinned ones where they belong, and move the others down until nothing is covered."""
    done = []
    for item in items:
        if item.pin:
            places[item.id] = item.pin
            done.append((*item.pin, item.width, item.height))
    for item in sorted((one for one in items if not one.pin), key=lambda one: places[one.id][1]):
        x, y = places[item.id]
        while covering := [box for box in done if x < box[0] + box[2] and box[0] < x + item.width
                           and y < box[1] + box[3] + BETWEEN / 2 and box[1] < y + item.height + BETWEEN / 2]:
            y = max(top + height for _, top, _, height in covering) + BETWEEN
        places[item.id] = x, y
        done.append((x, y, item.width, item.height))
