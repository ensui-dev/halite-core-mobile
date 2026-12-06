package dev.ensui.halite.licences

/**
 * An SPDX licence expression: `AND` binds tighter than `OR`, `WITH` names an exception,
 * brackets group. Operators in any case. The same grammar as the Rust tool's.
 */
sealed class Expr {
    data class Licence(val id: String, val exception: String? = null) : Expr()
    data class And(val a: Expr, val b: Expr) : Expr()
    data class Or(val a: Expr, val b: Expr) : Expr()

    /** Every licence and exception id, in order, once each. */
    fun ids(): List<String> {
        val out = LinkedHashSet<String>()
        fun walk(e: Expr) {
            when (e) {
                is Licence -> { out += e.id; e.exception?.let { out += it } }
                is And -> { walk(e.a); walk(e.b) }
                is Or -> { walk(e.a); walk(e.b) }
            }
        }
        walk(this)
        return out.toList()
    }

    /** Whether it can be met with licences [ok] accepts (`MIT`, `Apache-2.0 WITH LLVM-exception`). */
    fun satisfiedBy(ok: (String) -> Boolean): Boolean = when (this) {
        is Licence -> ok(if (exception == null) id else "$id WITH $exception")
        is And -> a.satisfiedBy(ok) && b.satisfiedBy(ok)
        is Or -> a.satisfiedBy(ok) || b.satisfiedBy(ok)
    }

    /** Operands in a fixed order and repeats dropped, so `A OR B` equals `B OR A`. */
    fun normalised(): Expr {
        fun flatten(e: Expr, and: Boolean, out: MutableList<Expr>) {
            when {
                e is And && and -> { flatten(e.a, true, out); flatten(e.b, true, out) }
                e is Or && !and -> { flatten(e.a, false, out); flatten(e.b, false, out) }
                else -> out += e.normalised()
            }
        }
        if (this is Licence) return this
        val and = this is And
        val parts = mutableListOf<Expr>().also { flatten(this, and, it) }.distinct().sortedBy { it.toString() }
        return parts.reduce { x, y -> if (and) And(x, y) else Or(x, y) }
    }

    private val precedence: Int get() = when (this) { is Or -> 0; is And -> 1; is Licence -> 2 }

    private fun side(parent: Int) = if (precedence < parent) "($this)" else toString()

    /** The canonical form, brackets only where needed (final: data classes would replace it). */
    final override fun toString(): String = when (this) {
        is Licence -> if (exception == null) id else "$id WITH $exception"
        is And -> "${a.side(1)} AND ${b.side(1)}"
        is Or -> "${a.side(0)} OR ${b.side(0)}"
    }

    companion object {
        /** Parses an expression; `MIT/Apache-2.0` (the old slash) counts as `OR`. */
        fun parse(s: String): Expr {
            val tokens = tokens(s)
            var at = 0
            fun peek() = tokens.getOrNull(at)
            fun next() = tokens.getOrNull(at++)
            fun fail(why: String): Nothing = throw IllegalArgumentException("\"$s\": $why")
            lateinit var or: () -> Expr
            fun atom(): Expr = when (val t = next()) {
                "(" -> or().also { if (next() != ")") fail("a bracket isn't closed") }
                null -> fail("it ends where a licence should be")
                ")", "AND", "OR", "WITH" -> fail("$t where a licence should be")
                else -> if (peek() == "WITH") {
                    next()
                    val e = next()
                    if (e == null || e in OPERATORS) fail("nothing after WITH in $t WITH")
                    Licence(t, e)
                } else Licence(t)
            }
            fun and(): Expr {
                var left = atom()
                while (peek() == "AND") { next(); left = And(left, atom()) }
                return left
            }
            or = {
                var left = and()
                while (peek() == "OR") { next(); left = Or(left, and()) }
                left
            }
            val e = or()
            if (at < tokens.size) fail("something after the end (${tokens[at]})")
            return e
        }

        private val OPERATORS = setOf("(", ")", "AND", "OR", "WITH")

        private fun tokens(s: String): List<String> {
            val out = mutableListOf<String>()
            val word = StringBuilder()
            fun flush() {
                if (word.isEmpty()) return
                val w = word.toString()
                out += when (w.uppercase()) { "AND", "OR", "WITH" -> w.uppercase(); else -> w }
                word.clear()
            }
            for (c in s) when {
                c == '(' || c == ')' -> { flush(); out += c.toString() }
                c == '/' -> { flush(); out += "OR" }
                c.isWhitespace() -> flush()
                else -> word.append(c)
            }
            flush()
            return out
        }
    }
}

/** The allowed licences, and extra ones allowed for named modules only (`group:name`). */
class Policy(val allow: List<String>, val exceptions: Map<String, List<String>> = emptyMap()) {
    fun allows(module: String, licence: Expr): Boolean {
        val extra = exceptions[module].orEmpty()
        return licence.satisfiedBy { it in allow || it in extra }
    }

    companion object {
        /**
         * The suite's policy, the same as `deny.toml` in the core repository (a test keeps them
         * equal): licences compatible with shipping MIT-licensed apps.
         */
        val SUITE_ALLOW = listOf(
            "MIT", "Apache-2.0", "Apache-2.0 WITH LLVM-exception", "BSD-2-Clause", "BSD-3-Clause",
            "ISC", "Unicode-3.0", "Zlib", "CC0-1.0", "BSL-1.0",
        )
    }
}
