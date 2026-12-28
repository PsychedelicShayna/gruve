"""The inputs of a node as the canvas shows them, and which of them a new wire takes."""
from collections import namedtuple

# `argument` is an index into node.arguments, or None while the input is open. `parameter` is the one of the
# function, as far as that is known. An input that is needed has to get something before the function can run.
Port = namedtuple("Port", "name argument parameter is_needed")


def find_ports(node, function=None):
    """All inputs of a node: what it gets now, and what it could get. `function` describes what it calls."""
    if node.kind == "call":
        return _find_call_ports(node, function) if function else _count_ports(node, "+")
    if node.kind == "expression":  # Its wires are part of the text, so only those exist.
        return [Port(argument.key, index, None, False) for index, argument in enumerate(node.arguments)]
    return _count_ports(node, {"or": "or", "list": "+", "return": "+"}.get(node.kind))


def _count_ports(node, open_name):
    ports = [Port(argument.key if argument.kind == "named" else str(index + 1), index, None, False)
             for index, argument in enumerate(node.arguments)]
    return ports + [Port(open_name, None, None, not ports)] if open_name else ports


def _find_call_ports(node, function):
    plain = [one.name for one in function.parameters if one.kind in ("plain", "positional")]
    known = {one.name for one in function.parameters if one.kind not in ("rest", "others")}
    has_rest = any(one.kind == "rest" for one in function.parameters)
    given, rest, loose, has_spread = {}, [], [], False
    for index, argument in enumerate(node.arguments):
        has_spread |= argument.kind.startswith("spread")
        if argument.kind == "at" and not has_spread and argument.key < len(plain):
            given[plain[argument.key]] = index
        elif argument.kind == "named" and argument.key in known:
            given[argument.key] = index
        elif argument.kind == "at" and not has_spread and has_rest:
            rest.append(index)
        else:
            loose.append(index)
    ports = []
    for one in function.parameters:
        if one.kind == "rest":
            ports += [Port(f"{one.name}#{number}", index, one, False) for number, index in enumerate(rest, 1)]
            ports.append(Port(one.name, None, one, not rest and not has_spread and not plain))
        elif one.kind != "others":
            index = given.get(one.name)
            ports.append(Port(one.name, index, one, index is None and one.default is None and not has_spread))
    return ports + [Port(node.arguments[index].text, index, None, False) for index in loose]


def choose_port(ports):
    """Where a wire goes that is dropped on the node as a whole: to words before settings, and to what is open."""
    def is_for_words(port):
        one = port.parameter
        return not one or one.name != "function" and "Callable" not in one.annotation
    ready = [port for port in ports if (port.argument is None or port.is_needed) and is_for_words(port)]
    return next((port for port in ready if port.is_needed), ready[0] if ready else None)
