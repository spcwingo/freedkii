import ghidra.app.script.GhidraScript;
import ghidra.program.model.lang.Register;
import ghidra.program.model.listing.Function;
import ghidra.program.model.listing.Instruction;
import ghidra.program.model.listing.InstructionIterator;
import ghidra.program.model.scalar.Scalar;

/**
 * Index every instruction that uses one of the given hexadecimal offsets as a
 * structure displacement: `mov eax, [edi + 0x43c]`, `mov [eax + 0x2a0], cx`.
 *
 * This is the per-offset view of the whole program, so a recovered definition
 * map can be turned into the list of readers without decompiling every
 * function by hand. Stack frames are skipped (an offset reached through `esp`
 * or `ebp` is a local, not a field), and the operand number is printed so a
 * read can be told from a write.
 *
 * Usage, after a normal headless open:
 *
 *     -postScript Fields.java 0x43c 0x448 0x44a
 *
 * Each hit is printed as `<offset> <address> <function> <operand> <text>`, one
 * line per hit, which is easy to sort, count or grep.
 */
public class Fields extends GhidraScript {
    @Override
    public void run() throws Exception {
        for (String arg : getScriptArgs()) {
            long target = Long.decode(arg);
            println("== " + arg + " ==");
            int hits = 0;
            InstructionIterator it = currentProgram.getListing().getInstructions(true);
            while (it.hasNext()) {
                Instruction ins = it.next();
                boolean match = false;
                boolean stackBase = false;
                int operand = -1;
                for (int op = 0; op < ins.getNumOperands() && !match; op++) {
                    Object[] objects = ins.getOpObjects(op);
                    boolean hasOffset = false;
                    for (Object object : objects) {
                        if (object instanceof Scalar && ((Scalar) object).getValue() == target) {
                            hasOffset = true;
                        }
                        if (object instanceof Register) {
                            String name = ((Register) object).getName().toLowerCase();
                            if (name.equals("esp") || name.equals("ebp") || name.equals("sp")
                                    || name.equals("bp")) {
                                stackBase = true;
                            }
                        }
                    }
                    if (hasOffset && !stackBase) {
                        match = true;
                        operand = op;
                    }
                }
                if (match) {
                    hits++;
                    Function f = getFunctionContaining(ins.getAddress());
                    String where = f == null ? "(no function)" : f.getEntryPoint() + " " + f.getName();
                    println(String.format("%s %s %s op%d %s", arg, ins.getAddress(), where, operand,
                            ins.toString()));
                }
            }
            println("== " + arg + ": " + hits + " hits ==");
        }
    }
}
