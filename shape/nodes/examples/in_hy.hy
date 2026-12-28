(import gruve *)
(import re)


(defn [node] quietly [said]
  "Softens words in capitals. The body is Hy, a Lisp."
  (re.sub r"\b[A-Z]{3,}\b" (fn [found] (.capitalize (.group found 0))) said))
