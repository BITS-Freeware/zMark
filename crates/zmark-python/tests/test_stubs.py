"""The Python binding's type information (decision 0060): the package
ships `py.typed` and `_zmark.pyi`, and the stub matches the compiled
module it describes. Runs against the installed wheel, so it checks the
files the wheel carries.

Every public name the native module `zmark._zmark` has must be in the
stub, and every name in the stub must be in the module. Each function,
method and constructor must take the same parameters, in the same order,
of the same kind (positional or keyword-only), with defaults in the same
places; each attribute must be a property in the stub. The stub's types
are not checked: the compiled module carries none to compare. Standard
library only, so the check needs nothing installed.
"""

import ast
import inspect
import sys

import os
import unittest

import zmark
import zmark._zmark as native

# Dunder methods the stub may declare that every class has at runtime.
IGNORED_DUNDERS = {"__init__", "__new__", "__module__", "__doc__", "__dict__", "__weakref__"}


def stub_params(function):
    """The parameters of a stub `def` as (name, kind, has_default)."""
    args = function.args
    positional = args.posonlyargs + args.args
    defaults = [None] * (len(positional) - len(args.defaults)) + list(args.defaults)
    params = []
    for arg, default in zip(positional, defaults):
        params.append((arg.arg, "positional", default is not None))
    if args.vararg is not None:
        params.append((args.vararg.arg, "var", False))
    for arg, default in zip(args.kwonlyargs, args.kw_defaults):
        params.append((arg.arg, "keyword", default is not None))
    if args.kwarg is not None:
        params.append((args.kwarg.arg, "varkw", False))
    if params and params[0][0] in ("self", "cls"):
        params = params[1:]
    return params


def runtime_params(signature):
    kinds = {
        inspect.Parameter.POSITIONAL_ONLY: "positional",
        inspect.Parameter.POSITIONAL_OR_KEYWORD: "positional",
        inspect.Parameter.VAR_POSITIONAL: "var",
        inspect.Parameter.KEYWORD_ONLY: "keyword",
        inspect.Parameter.VAR_KEYWORD: "varkw",
    }
    params = [
        (param.name, kinds[param.kind], param.default is not inspect.Parameter.empty)
        for param in signature.parameters.values()
    ]
    if params and params[0][0] in ("self", "cls"):
        params = params[1:]
    return params


def decorators(function):
    return {
        decorator.id if isinstance(decorator, ast.Name) else getattr(decorator, "attr", "")
        for decorator in function.decorator_list
    }


def stub_problems(stub_path):
    with open(stub_path, encoding="utf-8") as handle:
        tree = ast.parse(handle.read(), stub_path)
    problems = []
    stub_names = {}
    for node in tree.body:
        if isinstance(node, (ast.FunctionDef, ast.ClassDef)):
            stub_names[node.name] = node
    runtime_names = {name for name in dir(native) if not name.startswith("_")}
    for missing in sorted(runtime_names - set(stub_names)):
        problems.append(f"{missing}: in the module, not in the stub")
    for extra in sorted(set(stub_names) - runtime_names):
        problems.append(f"{extra}: in the stub, not in the module")

    for name in sorted(runtime_names & set(stub_names)):
        node = stub_names[name]
        runtime = getattr(native, name)
        if isinstance(node, ast.FunctionDef):
            if inspect.isclass(runtime):
                problems.append(f"{name}: a class in the module, a function in the stub")
                continue
            check_signature(name, node, runtime, problems)
            continue
        if not inspect.isclass(runtime):
            problems.append(f"{name}: a class in the stub, not in the module")
            continue
        if issubclass(runtime, BaseException):
            continue
        check_class(name, node, runtime, problems)

    return problems, len(stub_names)


def check_signature(name, node, runtime, problems):
    try:
        signature = inspect.signature(runtime)
    except (TypeError, ValueError):
        problems.append(f"{name}: the module carries no signature to check")
        return
    expected = runtime_params(signature)
    actual = stub_params(node)
    if expected != actual:
        problems.append(f"{name}: the module takes {expected}, the stub {actual}")


def check_class(name, node, runtime, problems):
    members = {}
    for item in node.body:
        if isinstance(item, ast.FunctionDef):
            members[item.name] = item
    runtime_members = {
        attribute
        for attribute in vars(runtime)
        if not attribute.startswith("__") or attribute == "__repr__"
    }
    stub_members = {member for member in members if member not in IGNORED_DUNDERS}
    for missing in sorted(runtime_members - stub_members):
        problems.append(f"{name}.{missing}: in the module, not in the stub")
    for extra in sorted(stub_members - runtime_members):
        problems.append(f"{name}.{extra}: in the stub, not in the module")
    # The constructor: the class's own signature against the stub's
    # `__init__`; a class the module builds itself has neither.
    try:
        constructor = inspect.signature(runtime)
    except (TypeError, ValueError):
        constructor = None
    if constructor is not None:
        if "__init__" not in members:
            problems.append(f"{name}: the module constructs it, the stub has no __init__")
        else:
            expected = runtime_params(constructor)
            actual = stub_params(members["__init__"])
            if expected != actual:
                problems.append(f"{name}(): the module takes {expected}, the stub {actual}")
    elif "__init__" in members:
        problems.append(f"{name}: the stub has __init__, the module cannot construct it")
    for member in sorted(runtime_members & stub_members):
        value = vars(runtime)[member]
        stub = members[member]
        is_property = "property" in decorators(stub)
        if inspect.isgetsetdescriptor(value) or isinstance(value, property):
            if not is_property:
                problems.append(f"{name}.{member}: an attribute in the module, not a property in the stub")
            continue
        if is_property:
            problems.append(f"{name}.{member}: a method in the module, a property in the stub")
            continue
        if isinstance(value, staticmethod) or "staticmethod" in decorators(stub):
            if not (isinstance(value, staticmethod) or type(value).__name__ == "builtin_function_or_method"):
                problems.append(f"{name}.{member}: a static method in the stub only")
            value = getattr(runtime, member)
        check_signature(f"{name}.{member}", stub, value, problems)


class Stubs(unittest.TestCase):
    def test_the_package_ships_its_type_information(self):
        directory = os.path.dirname(zmark.__file__)
        self.assertTrue(os.path.isfile(os.path.join(directory, "py.typed")))
        self.assertTrue(os.path.isfile(os.path.join(directory, "_zmark.pyi")))

    def test_the_stubs_match_the_compiled_module(self):
        stub = os.path.join(os.path.dirname(zmark.__file__), "_zmark.pyi")
        problems, names = stub_problems(stub)
        self.assertEqual(problems, [], "the type stubs disagree with the compiled module")
        self.assertGreaterEqual(names, 8)


if __name__ == "__main__":
    unittest.main()
