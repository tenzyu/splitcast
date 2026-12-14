"""Synchronous Python host bindings for the Rust resource graph.

The graph owns mount/readiness/observation/retirement ordering. Python host
objects own external handles and implement only their own operations.
"""
import ctypes as c
import os
import threading

CALLBACK = c.CFUNCTYPE(c.c_int32, c.c_size_t, c.c_uint32, c.c_uint32)


class Host:
    def mount(self, *inputs):
        pass

    def ready(self, *inputs):
        return True

    def observe(self, *inputs):
        pass

    def retire(self, *inputs):
        return True


class Graph:
    def __init__(self, declarations):
        """Each declaration is (Host, tuple of Host dependencies)."""
        self.nodes = tuple(declarations)
        self.thread = threading.get_ident()
        self.running = False
        index = {id(host): i for i, (host, _) in enumerate(self.nodes)}
        if len(index) != len(self.nodes):
            raise ValueError("duplicate host")
        offsets, deps = [0], []
        for _, inputs in self.nodes:
            deps.extend(index[id(dep)] for dep in inputs)
            offsets.append(len(deps))
        self.errors = []
        self.callback = CALLBACK(self._dispatch)
        self.lib = c.CDLL(os.environ["ZC_REACTIVE_FFI"])
        self.lib.zc_graph_new.argtypes = [c.c_size_t, c.POINTER(c.c_size_t),
                                        c.POINTER(c.c_uint32), c.c_size_t, c.c_size_t, CALLBACK]
        self.lib.zc_graph_new.restype = c.c_void_p
        self.lib.zc_graph_step.argtypes = [c.c_void_p, c.c_uint32]
        self.lib.zc_graph_step.restype = c.c_int32
        self.lib.zc_graph_mounted.argtypes = [c.c_void_p]
        self.lib.zc_graph_mounted.restype = c.c_size_t
        self.lib.zc_graph_free.argtypes = [c.c_void_p]
        self.lib.zc_graph_free.restype = None
        o = (c.c_size_t * len(offsets))(*offsets)
        d = (c.c_uint32 * len(deps))(*deps)
        self.handle = self.lib.zc_graph_new(len(self.nodes), o, d, len(deps), 0, self.callback)
        if not self.handle:
            raise ValueError("invalid foreign declaration graph")

    def _dispatch(self, _context, node, phase):
        try:
            host, inputs = self.nodes[node]
            method = (host.mount, host.ready, host.observe, host.retire)[phase]
            result = method(*inputs)
            return 1 if phase in (1, 3) and not result else 0
        except BaseException as error:
            # Never let a Python exception cross the C ABI. Rust retains any
            # acquired owner and its dependency closure on ready/retire error.
            self.errors.append(error)
            return -1

    def step(self, op):
        if threading.get_ident() != self.thread or not self.handle or self.running:
            raise RuntimeError("graph must stay on its owning thread")
        before = len(self.errors)
        self.running = True
        try:
            result = self.lib.zc_graph_step(self.handle, op)
        finally:
            self.running = False
        if result < 0:
            if len(self.errors) > before:
                raise RuntimeError("foreign resource operation failed") from self.errors[before]
            raise RuntimeError("invalid graph or faulted runtime")
        return result == 0

    def start(self):
        return self.step(0)

    def observe(self):
        return self.step(1)

    def shutdown(self):
        return self.step(2)

    @property
    def mounted(self):
        if threading.get_ident() != self.thread or not self.handle or self.running:
            raise RuntimeError("graph unavailable")
        return self.lib.zc_graph_mounted(self.handle)

    def close(self):
        if threading.get_ident() != self.thread or self.running:
            raise RuntimeError("wrong graph owner")
        if self.handle:
            self.lib.zc_graph_free(self.handle)
            self.handle = None
