# C# and Kotlin source analysis

Use `cover csharp "Api.cs";` or `cover kotlin "Api.kt";`. Bind to the
repository path and lexical symbol, e.g. `Api.cs::Api.Preview` or
`Api.kt::preview`. The namespace/package is used for lookup, not added to
that symbol. A source file need not be named after the class it contains.

* C#: `using Store;`, `using Orders = Store.Repository;`, and
  `using static Store.Log;` support calls such as `Repository.Load()`,
  `Orders.Load()`, and `Audit()` respectively.
* Kotlin: exact, `as` and star imports support named declarations, object
  members and top-level functions. Both adapters also search same-package
  declarations, explicit qualified names, and the enclosing class for
  simple or `this.` calls. Missing and ambiguous matches stay unknown.
  A parameter or preceding local binding shadows a bare method or imported
  name: `Save()` can be an unknown callback even when `this.Save()` resolves.

Literal file paths can yield `fs.read` or `fs.write`: examples include
`File.ReadAllText("orders.csv")`, `System.IO.File.AppendAllText("log.txt", line)`
and Kotlin `File("log.txt").appendText(line)` or `Path("orders.csv").readText()`.
Declare `resource Orders file "orders.csv";` and `effects [fs.read Orders];`
to allow that read. SQL calls such as C# `db.Query<int>(...)`/`db.Execute(...)` and Kotlin
`db.executeQuery(...)`/`db.executeUpdate(...)` use the shared SQL classifier
on a positional first argument. The SQL determines read versus write, not
the method name. Computed or interpolated arguments and unsupported SQL
remain gaps. Resolved calls propagate effects and gaps to callers.

This is a syntax inventory, not Roslyn, JVM or runtime attribution. Assume
one namespace or package per file. No cross-file global usings, overload
selection, inferred instance types, extension dispatch, or project/classpath
filtering. Framework API spellings can match user-defined methods. Paths are
not evaluated or normalized. A missing effect is not proof of purity.
